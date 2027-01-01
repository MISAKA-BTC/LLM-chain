//! RFC-0016 award tied to a signed EXEC slot and its own selected-parent
//! subsidy. Entries share the normal native kernel journal and rollback delta.
use super::*;
use super::qf1_terminal_court::{TABLE, key};
use crate::palw_model_market_v1::{
    moe2::{award_reference::Moe2AwardReference, settlement::{Moe2ExecSlot, Moe2WorkerRelease}},
    moe3::{MarketAmounts, purchased_position_split, reservation::ReservationBook, source_legs},
};
use crate::palw_security_certification_v1::Fow1CertificationSubjectV1;
use crate::palw_tb1::qf1_work_carrier::CertifiedQf1Work;
use crate::tx::ScriptPublicKey;

#[cfg(test)]
mod attempt_restore_tests;
#[cfg(test)]
mod debit_tests;
mod bft_release;
mod winner_permit;
mod exec_credit;
pub(crate) mod minimal_review;
pub use minimal_review::MinimalReviewAwardReceiptV2;
pub mod gc2_confirmation;
mod gc2_discovery;
mod gc2_settlement;
#[cfg(all(test,feature="private-integration-config"))]
mod gc2_release_regression;
pub(in crate::palw_state_v2) use gc2_settlement::ReleaseEdge;
mod maturity_candidate;
mod paired_fill;
mod position_fill;
pub(crate) use position_fill::permanent;
use position_fill::install_market;
mod maturity_progress;
mod maturity_receipt;
mod maturity;
mod maturity_codec;
mod worker_forfeiture;
mod worker_forfeiture_fold;
pub(in crate::palw_state_v2) use worker_forfeiture::LossEdge;
pub(crate) use worker_forfeiture::is_terminal as is_worker_forfeiture_terminal;
mod custody_view;
mod immediate_custody;
mod restored_funding;
mod issued_income;
pub(in crate::palw_state_v2) mod service_replay;
pub use custody_view::{DeferredCustodyAmounts, DeferredCustodyDebitView, DeferredCustodyPhase, DeferredCustodyPoint, DeferredCustodyView, WorkerForfeitureView};
pub(crate) use maturity_codec::{check_maturity_snapshot, scan_maturity_row};
pub use maturity_progress::{DeferredMaturityBudget, DeferredMaturityCharge};
/// Current one-model SourceReservation (237 B), fixed custody/quote/market
/// (1097 B including that reservation), and at most 3 PANEL + 64 BFT rows
/// of 72 B each. Keep the canonical wire format unchanged.
pub const MAX_DEFERRED_AWARD_CUSTODY_BYTES:usize=5921;
pub const MAX_DEFERRED_AUTHORITY_READ_BYTES:u64=super::gc2_original_receipt::MAX_AUTHORIZATION_READ_BYTES as u64;
impl DeferredMaturityBudget {
    /// Legacy storage-only sizing. New Original admission additionally
    /// binds the economic visit budget at the original registration clock.
    pub fn check_gc2_depth(self,original:u64,confirmation:u32)->Result<(),&'static str>{
        let (_,_,progress)=self.bounds(original)?;
        if confirmation==0 || (confirmation as usize)>gc2_discovery::Gc2Search::max_refs(progress,self.max_custody_bytes) {
            return Err("original custody and progress cannot retain the required GC2 depth");
        }
        Ok(())
    }
    pub(crate) fn check_gc2_depth_at(
        self, original:u64, confirmation:u32, genesis:Hash64, open_daa:u64,
    )->Result<(),&'static str>{
        gc2_discovery::MonetaryLimits::for_original(self,original,genesis,open_daa)?.require_depth(confirmation)
    }
    pub fn check_original_contract(self,depth:u64)->Result<(),&'static str>{
        self.bounds(depth)?;
        let required=maturity_receipt::MaturityReceipt::max_bytes(depth)?
            .max(MAX_DEFERRED_AWARD_CUSTODY_BYTES);
        if required>self.max_custody_bytes {
            return Err("maturity profile cannot retain the original signed source and receipt");
        }
        Ok(())
    }
}
#[cfg(test)]
pub(super) use maturity_progress::{MaturitySearch, advance_search};
pub(in crate::palw_state_v2) use maturity::{DeferredSourceDebit, advance_deferred_maturity_with_gc2};
pub(crate) use maturity_receipt::check_opening as check_maturity_opening;
pub use maturity_candidate::{DeferredAccountingPlan, DeferredCashPlan, DeferredMarketPlan, DeferredSettlementCandidate};
pub(crate) use winner_permit::{award_permit_horizon, validate_winner_permits};
/// A selected-state failure carries its authenticated root through the node's I/O boundary.
#[derive(Debug, thiserror::Error)]
#[error("{source}")]
pub struct SelectedStateError {
    pub root: Hash64,
    #[source]
    pub source: std::io::Error,
}

impl SelectedStateError {
    pub fn attach(root: Hash64, source: std::io::Error) -> std::io::Error {
        std::io::Error::new(source.kind(), Self { root, source })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FundingError {
    #[error("MOE3 model stopped by common admission")]
    Halted,
    #[error("MOE3 funding request differs from the accepted Original")]
    SourceMismatch,
    #[error("MOE3 claim refuted in Court case {0}")]
    Refuted(Hash64),
    #[error("{1}")]
    Reservation(std::io::ErrorKind, &'static str),
}

impl From<(std::io::ErrorKind, &'static str)> for FundingError {
    fn from((kind, reason): (std::io::ErrorKind, &'static str)) -> Self { Self::Reservation(kind, reason) }
}

impl FundingError {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Reservation(_, reason) => reason,
            Self::Refuted(_) => "MOE3 claim refuted by Court",
            Self::Halted => "MOE3 model stopped by common admission",
            Self::SourceMismatch => "MOE3 funding differs from the accepted Original",
        }
    }

    pub fn into_io(self) -> std::io::Error {
        use std::io::ErrorKind;
        let kind = match &self {
            Self::Reservation(kind, _) => *kind,
            Self::Halted => ErrorKind::PermissionDenied,
            Self::Refuted(_) | Self::SourceMismatch => ErrorKind::InvalidInput,
        };
        std::io::Error::new(kind, self)
    }
}

pub mod market_expiry;

pub const TAG: &[u8; 8] = b"MOE3PAY1";

/// A P2PKH destination derived directly from the salted genesis and the full
/// job reference. Spending it would require an ML-DSA verification key whose
/// address hash is this prescribed digest. No such key is generated.
pub fn funding_script(genesis: Hash64, reference: Moe2AwardReference) -> ScriptPublicKey {
    source_script(genesis, reference, false)
}

pub fn source_script(genesis: Hash64, reference: Moe2AwardReference, expiry_burn: bool) -> ScriptPublicKey {
    use sha3::{Digest, Sha3_512};
    let payload = Sha3_512::new().chain_update(if expiry_burn { b"MISAKA/private/MOE3/PQ-source/v2" } else { b"MISAKA/private/MOE3/PQ-source/v1" })
        .chain_update(genesis.as_bytes()).chain_update(reference.encode()).finalize().into();
    crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payload)
}

/// v5 custody output. Ordinary script execution always ends with false.
pub fn deferred_source_script(genesis: Hash64, reference: Moe2AwardReference) -> ScriptPublicKey {
    use sha3::{Digest, Sha3_512};
    let digest = Sha3_512::new().chain_update(b"MISAKA/PALW/MOE3/custody/v1")
        .chain_update(genesis.as_bytes()).chain_update(reference.encode()).finalize();
    // Two pushed fields, each dropped, followed by OP_FALSE. The output
    // stays in the UTXO set for a later, consensus-authorized debit.
    let script = [DEFERRED_CUSTODY_PREFIX, digest.as_slice(), DEFERRED_CUSTODY_SUFFIX].concat();
    ScriptPublicKey::from_vec(0, script)
}

const DEFERRED_CUSTODY_PREFIX: &[u8] = b"\x08MOE3LOCK\x75\x40";
const DEFERRED_CUSTODY_SUFFIX: &[u8] = &[0x75, 0x00];

pub fn is_deferred_source_script(script: &ScriptPublicKey) -> bool {
    script.version() == 0 && script.script().strip_prefix(DEFERRED_CUSTODY_PREFIX)
        .and_then(|rest| rest.strip_suffix(DEFERRED_CUSTODY_SUFFIX)).is_some_and(|digest| digest.len() == 64)
}

impl PalwChainStateV2 {
    pub fn moe3_source_script(&self, genesis: Hash64, job: Moe2AwardReference, expiry_burn: bool) -> ScriptPublicKey {
        if self.qf1_has_deferred_award(job.claim) {
            deferred_source_script(genesis, job)
        } else {
            source_script(genesis, job, expiry_burn)
        }
    }
}

/// RPC-only template request. The block commits the derived P2PKH script;
/// these request bytes do not consume the coinbase extra-data budget.
pub const SOURCE_REQUEST: &[u8; 8] = b"MOE3SRC1";

pub const SOURCE_REQUEST_V2: &[u8; 8] = b"MOE3SRC2";
pub const SOURCE_REQUEST_DEFERRED: &[u8; 8] = b"MOE3SRC3";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceContract {
    Legacy,
    Expiry,
    Deferred,
}

impl SourceContract {
    pub fn from_request(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(SOURCE_REQUEST_DEFERRED) { Some(Self::Deferred) }
        else if bytes.starts_with(SOURCE_REQUEST_V2) { Some(Self::Expiry) }
        else if bytes.starts_with(SOURCE_REQUEST) { Some(Self::Legacy) }
        else { None }
    }

    pub fn matches_source(self, expiry_active: bool) -> bool {
        match self {
            Self::Legacy => !expiry_active,
            Self::Expiry => expiry_active,
            Self::Deferred => true,
        }
    }

    pub fn script(self, genesis: Hash64, job: Moe2AwardReference) -> ScriptPublicKey {
        match self {
            Self::Legacy => source_script(genesis, job, false),
            Self::Expiry => source_script(genesis, job, true),
            Self::Deferred => deferred_source_script(genesis, job),
        }
    }
}

/// The paid Devnet source block commits to the Final it funds. Its own BASE
/// work validates the header but carries no separate claim for this subsidy.
const PAID_DEVNET_SOURCE_MARKER: &[u8; 8] = b"MDVSRC01";

pub fn paid_devnet_source_marker(claim: Hash64) -> Vec<u8> {
    [PAID_DEVNET_SOURCE_MARKER.as_slice(), claim.as_byte_slice()].concat()
}

pub fn paid_devnet_source_claim(coinbase_payload: &[u8]) -> Option<Hash64> {
    let extra = crate::coinbase::coinbase_payload_extra_data(coinbase_payload)?;
    let (extra, _) = crate::palw_exec_v2_anchor::palw_exec_v2_anchor_split(extra).ok()?;
    Some(Hash64::from_bytes(extra.strip_prefix(PAID_DEVNET_SOURCE_MARKER)?.try_into().ok()?))
}


/// Public source templates use the network admission schedule. Mainnet additionally
/// requires the governance manifest bound to its genesis.
pub fn public_source_active(params: &crate::config::params::Params, daa: u64) -> bool {
    params.palw_common_admission_v1_fence().is_some_and(|f| f.is_active(daa))
        && params.palw_common_admission_active_at(daa)
}

pub fn source_template_request(genesis: Hash64, reference: Moe2AwardReference) -> Vec<u8> {
    source_template_request_at(genesis, reference, false)
}

pub fn source_template_request_at(genesis: Hash64, reference: Moe2AwardReference, expiry_burn: bool) -> Vec<u8> {
    let tag = if expiry_burn { SOURCE_REQUEST_V2 } else { SOURCE_REQUEST };
    source_request_bytes(genesis, reference, tag)
}

pub fn deferred_source_template_request(genesis: Hash64, reference: Moe2AwardReference) -> Vec<u8> {
    source_request_bytes(genesis, reference, SOURCE_REQUEST_DEFERRED)
}

fn source_request_bytes(genesis: Hash64, reference: Moe2AwardReference, tag: &[u8; 8]) -> Vec<u8> {
    // gRPC represents extra_data as a UTF-8 string, whereas wRPC uses bytes.
    let wire = [genesis.as_byte_slice().as_slice(), reference.encode().as_slice()].concat();
    [tag.as_slice(), faster_hex::hex_string(&wire).as_bytes()].concat()
}

pub fn source_template_reference(genesis: Hash64, request: &[u8]) -> Result<Moe2AwardReference, &'static str> {
    let hex = request.strip_prefix(SOURCE_REQUEST).or_else(|| request.strip_prefix(SOURCE_REQUEST_V2)).or_else(|| request.strip_prefix(SOURCE_REQUEST_DEFERRED)).ok_or("missing MOE3 source request tag")?;
    let mut wire = [0; 64 + Moe2AwardReference::ENCODED_LEN];
    if hex.len() != 2 * wire.len() || faster_hex::hex_decode(hex, &mut wire).is_err() {
        return Err("invalid MOE3 source request encoding");
    }
    let encoded = wire.strip_prefix(genesis.as_byte_slice()).ok_or("MOE3 source request differs from the network genesis")?;
    Moe2AwardReference::decode(encoded).map_err(|e| e.reason())
}

#[derive(Clone, Debug, Eq, PartialEq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct AwardReceipt {
    pub source: Hash64,
    pub block: Hash64,
    pub work: Hash64,
    pub model: Hash64,
    pub reservation: Hash64,
    pub miner: PalwBondKeyV2,
    pub coinbase: u64,
    pub purchase: u64,
    pub lp_cash: u64,
    pub panel: u64,
    pub bft: u64,
    pub bft_authority: Hash64,
    pub bft_paid: bool,
    pub deadline: u64,
    /// Filled when the source contract reaches its market terminal.
    pub market_terminal: Option<Hash64>,
    /// Unused market cash at terminal decision. A v2 burn receipt records its disposal.
    pub unallocated_cash: u64,
    pub gross_atoms: u128,
    pub lp_atoms: u128,
    pub miner_atoms: u128,
}

impl AwardReceipt {
    /// A Minimal award is issued only once its own evidence is complete.
    /// Its stored deadline must still be the one signed in the original Job.
    fn check_minimal_window(
        &self, quote: &crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote, issued: u64,
    ) -> Result<(), &'static str> {
        if self.model != quote.model || self.deadline != quote.deadline || self.coinbase > quote.limits.max_reward
            || quote.plan != crate::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms
            || quote.valid_from > quote.deadline || issued > quote.deadline
            || (self.market_terminal == Some(self.block) && (issued < quote.valid_from || self.gross_atoms == 0))
        {
            return Err("Minimal issuance differs from the original signed quote");
        }
        Ok(())
    }

    /// For v2, a filled market and an expired market close on opposite sides
    /// of the original inclusive deadline. A pruned header supplies no clock.
    fn check_market_terminal_daa(&self, daa: u64) -> Result<(), &'static str> {
        if self.gross_atoms > 0 && daa > self.deadline {
            return Err("MOE3 market filled after its signed deadline");
        }
        if self.unallocated_cash > 0 && daa <= self.deadline {
            return Err("MOE3 market expired before its signed deadline elapsed");
        }
        Ok(())
    }

    /// The same checks apply to the first decision, the bounded retry and
    /// restored receipts observed by pruned and archival peers.
    pub fn check_conservation(&self) -> Result<(), &'static str> {
        let market = self.purchase.checked_add(self.lp_cash).ok_or("MOE3 market cash overflow")?;
        let (panel, bft, budget) = source_legs(self.coinbase.into());
        if self.coinbase == 0 || u128::from(self.panel) != panel || u128::from(self.bft) != bft
            || u128::from(self.lp_cash) != budget.lp_leg() || u128::from(self.purchase) != budget.purchase()
        {
            return Err("MOE3 coinbase legs differ from the authenticated source");
        }
        if self.miner_atoms.checked_add(self.lp_atoms) != Some(self.gross_atoms) {
            return Err("MOE3 purchased POSITION atoms do not balance");
        }
        match (self.market_terminal, self.gross_atoms) {
            (None, 0) if self.unallocated_cash == 0 => Ok(()),
            (Some(_), 0) if self.unallocated_cash == market => Ok(()),
            (Some(_), n) if n > 0 && self.unallocated_cash == 0 => {
                let split = purchased_position_split(n, self.lp_cash.into(), self.purchase.into())
                    .map_err(|_| "MOE3 invalid filled POSITION purchase")?;
                if split != (self.lp_atoms, self.miner_atoms) {
                    return Err("MOE3 receipt differs from the LP and miner purchase split");
                }
                Ok(())
            }
            _ => Err("MOE3 terminal market does not account for its source cash"),
        }
    }
}

pub(crate) fn row(kind: u8, id: &[u8]) -> Vec<u8> {
    let mut bytes = b"MOE3".to_vec();
    bytes.push(kind);
    bytes.extend_from_slice(id);
    bytes
}

#[derive(Clone, Copy, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct IssuedFunding {
    pub outpoint: crate::tx::TransactionOutpoint,
    pub output_value: u64,
    pub attempt: [u8; 32],
    pub source_daa: u64,
    pub expiry_close_slot: Option<(Hash64, u64)>,
}

#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(crate) struct LockedAward {
    subject: Hash64,
    policy: Hash64,
    award_daa: u64,
    award_blue: u64,
    output_remainder: u64,
    bft_service_planned: bool,
    market: PendingMarket,
    service: Vec<(Hash64, u64)>,
}

impl LockedAward {
    pub(crate) fn bft_service_planned(&self) -> bool { self.bft_service_planned }

    pub(crate) fn check(
        &self, route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64,
        receipt: &AwardReceipt, funding: &IssuedFunding,
    ) -> Result<(), &'static str> {
        let terms = super::qf1_terminal_court::deferred_award_contract(route, claim).ok_or("missing v5 award contract")?;
        let selected: Hash64 = route.aux_row(TABLE, &[super::qf1_terminal_court::POST_FINAL_SUBJECT.as_slice(), claim.as_byte_slice()].concat())
            .ok_or("missing v5 award Final")?;
        let service = self.service.iter().try_fold(0u64, |sum, (_, amount)| sum.checked_add(*amount));
        let expected_service = receipt.panel.checked_add(if self.bft_service_planned { receipt.bft } else { 0 });
        if receipt.bft_paid || self.policy != terms.policy_digest || self.subject != selected || self.market.claim != claim
            || !(funding.source_daa..=terms.last_award_daa).contains(&self.award_daa)
            || (funding.expiry_close_slot.is_some() && self.award_daa > receipt.deadline)
            || receipt.coinbase.checked_add(self.output_remainder) != Some(funding.output_value)
            || service.is_none() || service != expected_service
        {
            return Err("deferred MOE3 custody differs from the accepted award");
        }
        self.market.checked_source(receipt)?;
        Ok(())
    }
}

/// Inputs to the v5 economic precondition. This does not release a UTXO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DeferredEconomicReadiness {
    court_ready: bool,
    frontier_covers_award: bool,
    later_anchors: u64,
    required: u64,
}

impl DeferredEconomicReadiness {
    pub(super) fn ready(self) -> bool {
        self.required != 0 && self.court_ready && self.frontier_covers_award && self.later_anchors >= self.required
    }
}

/// The frontier and award must be comparable on the selected chain of the state being read.
fn frontier_covers_award(
    award: Hash64, award_blue: u64, frontier: (u64, Hash64), state_tip: Hash64,
    mut is_chain_ancestor: impl FnMut(Hash64, Hash64) -> bool,
) -> bool {
    let (frontier_blue, frontier_block) = frontier;
    frontier_block != Hash64::default() && frontier_blue >= award_blue
        && (frontier_blue != award_blue || frontier_block == award)
        && (award == frontier_block || is_chain_ancestor(award, frontier_block))
        && (frontier_block == state_tip || is_chain_ancestor(frontier_block, state_tip))
}

#[cfg(test)]
mod terminal_consumption_tests {
    use super::*;
    use super::super::gc2_original_receipt::{self, tests::{forfeiture_manifest_fixture, install_forfeiture_source}};

    #[test]
    fn terminal_award_reauthenticates_contract_specific_consumption() {
        let h = Hash64::from_u64_word;
        for gc2 in [false, true] {
            let (mut route, legacy, _, mut receipt, funding, _) = maturity_receipt::restore_tests::fixture(false);
            let (claim, label, consumed_key, consumed_value) = if gc2 {
                let claim = install_forfeiture_source(&mut route, &forfeiture_manifest_fixture(), h(7), 2,
                    receipt.reservation, h(34), h(33), 30);
                let source = gc2_original_receipt::read_source(&route, claim).unwrap().unwrap();
                receipt.work = source.subject.work_key;
                let label = crate::palw_gc2::container_attempt_label(source.subject.attempt);
                let key = [gc2_original_receipt::CONSUMED_ATTEMPT, source.subject.attempt.as_byte_slice()].concat();
                (claim, label, key, borsh::to_vec(&(claim, receipt.work)).unwrap())
            } else {
                (legacy, funding.attempt, row(b'a', &funding.attempt), borsh::to_vec(&legacy).unwrap())
            };
            receipt.market_terminal = Some(h(40));
            receipt.unallocated_cash = receipt.purchase + receipt.lp_cash;
            receipt.check_conservation().unwrap();
            route.aux.insert((TABLE, row(b'r', claim.as_byte_slice())), borsh::to_vec(&receipt).unwrap());
            for key in [row(b's', receipt.source.as_byte_slice()), row(b'w', receipt.work.as_byte_slice())] {
                route.aux.insert((TABLE, key), borsh::to_vec(&claim).unwrap());
            }
            if gc2 {
                route.aux.insert((TABLE, row(b'a', &label)), borsh::to_vec(&claim).unwrap());
            }
            let mut state = PalwChainStateV2::genesis();
            state.kernel_route = Some(route);
            assert!(state.moe3_terminal_award(claim, &label).is_none());
            let route = state.kernel_route.as_mut().unwrap();
            if gc2 { route.aux.remove(&(TABLE, row(b'a', &label))); }
            route.aux.insert((TABLE, consumed_key), consumed_value);
            assert_eq!(state.moe3_terminal_award(claim, &label), Some(receipt));
            let mut wrong = label;
            wrong[0] ^= 1;
            assert!(state.moe3_terminal_award(claim, &wrong).is_none());
        }
    }
}

pub(crate) fn funding_owner_key(outpoint: crate::tx::TransactionOutpoint) -> Vec<u8> {
    let mut key = row(b'O', outpoint.transaction_id.as_byte_slice());
    key.extend_from_slice(&outpoint.index.to_be_bytes());
    key
}

pub(super) fn position(model: Hash64, miner: PalwBondKeyV2) -> Vec<u8> {
    let mut key = row(b'p', model.as_byte_slice());
    key.extend_from_slice(miner.0.transaction_id.as_byte_slice());
    key.extend_from_slice(&miner.0.index.to_be_bytes());
    key
}

impl PalwChainStateV2 {
    /// Pending winners spend the market allocation of their already accepted award.
    fn market_retry_authorized(&self, claim: Hash64, receipt: &AwardReceipt, daa: u64, cut: Option<u64>) -> Result<bool, PalwStateV2Error> {
        if !self.fast_final_new_effects_checked(claim)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid FastFinal600 market contract"))? {
            return Ok(false);
        }
        let route = self.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("missing MOE3 retry ledger"))?;
        if !winner_permit::qualified(route, claim) {
            return Ok(self.model_mining_authorized_at_cut(receipt.model, daa, cut));
        }
        award_permit_horizon(route, claim, receipt.reservation).map_err(PalwStateV2Error::DeltaMismatch)?;
        Ok(!self.common_model_stopped(receipt.model) && !self.retirement_review(receipt.model).is_some_and(|case| case.active(daa)))
    }

    /// Observe a completed market leg and the three one-use records in one pinned state.
    pub fn moe3_terminal_award(&self, claim: Hash64, attempt: &[u8; 32]) -> Option<AwardReceipt> {
        let route = self.kernel_route.as_ref()?;
        let receipt: AwardReceipt = route.aux_row(TABLE, &row(b'r', claim.as_byte_slice()))?;
        receipt.market_terminal?;
        receipt.check_conservation().ok()?;
        if route.aux_row::<Hash64>(TABLE, &row(b's', receipt.source.as_byte_slice())) != Some(claim) { return None; }
        let owns = self.award_owns_consumption_at(claim, attempt, receipt.work, |source| Moe2AwardReference {
            claim, attempt: *attempt, close: source.work.execution_anchor, slot: source.work.exec_slot,
            reservation: receipt.reservation,
        }).ok()?;
        owns.then_some(receipt)
    }

    /// Resolve a template commitment against an unspent slot and its accepted
    /// Final. Candidate acceptance still reprices and checks the complete work.
    pub fn moe3_template_original(&self, job: Moe2AwardReference, daa: u64, protocol_cut: Option<u64>) -> Result<Hash64, &'static str> {
        self.moe3_funding_status(job, daa, protocol_cut).map_err(|error| error.reason())
    }

    pub fn moe3_funding_status(
        &self, job: Moe2AwardReference, daa: u64, protocol_cut: Option<u64>,
    ) -> Result<Hash64, FundingError> {
        use std::io::ErrorKind::*;
        job.check_parent_unspent(self).map_err(|reason| (AlreadyExists, reason))?;
        let row = job.reservation_status(self, daa)?;
        let model = row.model.ok_or((InvalidData, "MOE3 reservation lacks its model"))?.0;
        let subject = self.qf1_final_attempt_owner_for(job)
            .map_err(|_| (InvalidData, "invalid full-width MOE3 Final source"))?
            .ok_or((NotFound, "missing MOE3 Final for attempt"))?;
        let receipt = self.fow1_public_final_receipt(&subject.as_bytes()).ok_or((NotFound, "missing MOE3 Final receipt"))?;
        if receipt.claim != job.claim { return Err((InvalidInput, "MOE3 Final belongs to another claim").into()); }
        if self.common_model_stopped(model) { return Err(FundingError::Halted); }
        let permitted = if self.tb1_winner_close_assignment(job.close).is_some() {
            !self.retirement_review(model).is_some_and(|case| case.active(daa))
        } else {
            self.model_mining_authorized_at_cut(model, daa, protocol_cut)
        };
        if !permitted || self.moe3_market(model).is_none() {
            return Err((PermissionDenied, "MOE3 model unavailable for funding").into());
        }
        if self.qf1_court_outcome_at(job.claim, daa) == Some(Qf1CourtOutcome::Refuted) {
            return Err(match self.qf1_first_refutation(job.claim) {
                Some(receipt) => FundingError::Refuted(receipt.case),
                None => (InvalidData, "missing MOE3 Court refutation receipt").into(),
            });
        }
        if !self.qf1_award_court_ready(job.claim, daa) {
            return Err((WouldBlock, "MOE3 funding requires a released Court decision").into());
        }
        if self.minimal_review_original_offer(job.claim).map_err(|_| (InvalidData, "invalid minimal Original contract"))?.is_some() {
            let nominal=self.minimal_review_nominal_reward(job.claim)
                .map_err(|_| (WouldBlock, "minimal award awaits native CCU approval"))?
                .ok_or((InvalidData, "minimal Original lacks native reward terms"))?;
            self.minimal_review_reward_quote(job.claim,nominal.reward)
                .map_err(|_| (WouldBlock, "minimal award awaits fee finalization"))?
                .ok_or((InvalidData, "minimal Original lacks fee finalization owner"))?;
        } else {
            self.qf1_deferred_award_ready(job.claim, subject, daa).map_err(|reason| (WouldBlock, reason))?;
        }
        self.fow1_public_original(job.claim).ok_or(FundingError::Reservation(NotFound, "missing MOE3 registered Original"))
    }

    pub fn moe3_service_plan(&self, period: u64) -> Option<(Hash64, crate::palw_tb1::mad2_admission::service::Plan)> {
        self.read_service_plan(period).ok().flatten()
    }

    pub fn read_service_plan(&self, period: u64)
        -> Result<Option<(Hash64, crate::palw_tb1::mad2_admission::service::Plan)>, PalwStateV2Error>
    {
        let route = self.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("missing MOE3 service ledger"))?;
        let Some(bytes) = route.aux.get(&(TABLE, row(b'f', &period.to_be_bytes()))) else { return Ok(None) };
        decode_service_plan(period, bytes).map(Some).map_err(|error| PalwStateV2Error::CarriageInconsistent(error.to_string()))
    }

    /// Check restored source contracts against the network's immutable issuance boundary.
    pub fn check_moe3_funding_policy(&self, params: &crate::config::params::Params) -> Result<(), PalwStateV2Error> {
        self.check_moe3_funding_headers(params, |block| {
            Ok(self.last_point().filter(|point| point.block == block).map(|point| point.daa_score))
        })
    }

    /// A pruned reader may only have the root-authenticated rows for historical
    /// blocks. When retained, the inclusion and selected-parent headers supply
    /// the two distinct clocks used when the award was applied.
    pub fn check_moe3_funding_headers(
        &self,
        params: &crate::config::params::Params,
        mut header_daa: impl FnMut(Hash64) -> Result<Option<u64>, PalwStateV2Error>,
    ) -> Result<(), PalwStateV2Error> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        let invalid = |why: &str| PalwStateV2Error::CarriageInconsistent(why.into());
        let pending_service = self.moe3_due_service_debit().map_err(invalid)?.map(|debit| debit.reference.claim);
        let prefix = row(b'r', &[]);
        for ((_, key), raw) in route.aux.range((TABLE, prefix.clone())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix)) {
            let receipt: AwardReceipt = borsh::from_slice(raw).map_err(|e| invalid(&e.to_string()))?;
            let funding = route.aux.get(&(TABLE, row(b'U', &key[prefix.len()..])))
                .map(|bytes| borsh::from_slice::<IssuedFunding>(bytes)).transpose().map_err(|e| invalid(&e.to_string()))?;
            let included = header_daa(receipt.block)?;
            let source = header_daa(receipt.source)?;
            let expected = match params.palw_current_protocol_cut() {
                None => Some(false),
                Some(cut) => included.map(|daa| daa >= cut).or_else(|| {
                    if source.is_some_and(|daa| daa >= cut) { Some(true) }
                    else if receipt.deadline < cut { Some(false) }
                    else { None }
                }),
            };
            if expected.is_some_and(|required| required != funding.is_some()) {
                return Err(invalid("MOE3 funding binding differs from award inclusion boundary"));
            }
            if let Some(funding) = funding {
                let claim = Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| invalid("invalid MOE3 award key"))?);
                let locked = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice())))
                    .map(|raw| LockedAward::decode_bounded(raw, MAX_DEFERRED_AWARD_CUSTODY_BYTES))
                    .transpose().map_err(invalid)?;
                if funding.expiry_close_slot.is_some() {
                    let included = included.or_else(|| self.last_point().filter(|p| p.block == receipt.block).map(|p| p.daa_score));
                    if included.is_some_and(|daa| !(funding.source_daa..=receipt.deadline).contains(&daa)) {
                        return Err(invalid("MOE3 award falls outside the original funding window"));
                    }
                    if locked.is_none() && receipt.market_terminal.is_none() {
                        self.check_pending_clock(claim, &receipt, &funding, included).map_err(invalid)?;
                    }
                }
                if let Some(locked) = &locked {
                    locked.check_service_plan(self, claim, &receipt, &funding).map_err(invalid)?;
                    self.check_moe3_maturity_headers(claim, &mut header_daa)?;
                    if included.is_some_and(|daa| daa != locked.award_daa) {
                        return Err(invalid("MOE3 custody DAA differs from its award header"));
                    }
                }
                if locked.is_none() && funding.expiry_close_slot.is_some() && self.last_point().is_some_and(|p| p.block == receipt.block) {
                    let debit = market_expiry::ServiceDebit::from_native_award(route,claim, &receipt, &funding).map_err(invalid)?;
                    if (debit.service_sompi > 0) != (pending_service == Some(claim)) {
                        return Err(invalid("missing or unexpected service debit at award tip"));
                    }
                }
                if funding.expiry_close_slot.is_some() && let Some(terminal) = receipt.market_terminal {
                    let terminal_daa = if terminal == receipt.block { included } else { header_daa(terminal)? }
                        .or_else(|| self.last_point().filter(|p| p.block == terminal).map(|p| p.daa_score));
                    if let Some(daa) = terminal_daa {
                        receipt.check_market_terminal_daa(daa).map_err(invalid)?;
                        if receipt.gross_atoms > 0
                            && let Some(origin) = minimal_review::position_origin(route, claim, &receipt).map_err(invalid)?
                        {
                            position_fill::resolve_at_fill(route, claim, &receipt, Some(origin), Some(daa)).map_err(invalid)?;
                        }
                        if included.is_some_and(|award_daa| daa < award_daa) {
                            return Err(invalid("MOE3 market terminal predates its award"));
                        }
                    }
                }
                let binding = route.aux.get(&(TABLE, super::bmr1::qf1::award_service_key(&key[prefix.len()..])))
                    .map(|raw| borsh::from_slice::<(Hash64, u64)>(raw)).transpose().map_err(|e| invalid(&e.to_string()))?;
                let expected_binding = params.palw_bmr1_policy.filter(|policy| funding.source_daa >= policy.from_daa)
                    .map(|policy| policy.period(funding.source_daa).map(|period| (policy.id(), period))
                        .ok_or_else(|| invalid("invalid BMR1 service period"))).transpose()?;
                if binding != expected_binding {
                    return Err(invalid("MOE3 service policy differs from the funding source"));
                }
                if params.restricted_model_authority_at(funding.source_daa) {
                    let policy = params.palw_bmr1_policy.filter(|p| funding.source_daa >= p.from_daa);
                    let period = expected_binding.map_or(funding.source_daa / crate::palw_tb1::mad2_admission::service::PERIOD_DAA, |v| v.1);
                    let planned = self.read_bmr1_service_plan(policy, period)?.map(|p| p.0);
                    let autonomous = params.autonomous_model_governance_at(funding.source_daa);
                    let owner = source_service_owner(self, !autonomous, autonomous, funding.source_daa,
                        self.mad2_admission_authority().map(|a| a.block), planned)?;
                    if owner != receipt.bft_authority || locked.as_ref().map_or(receipt.bft_paid, LockedAward::bft_service_planned) != planned.is_some() {
                        return Err(invalid("MOE3 award differs from original service entitlement"));
                    }
                }
                if source.is_some_and(|daa| daa != funding.source_daa) {
                    return Err(invalid("MOE3 funding source DAA differs from its header"));
                }
                if funding.expiry_close_slot.is_some() != params.moe3_market_burn_active(funding.source_daa) {
                    return Err(invalid("MOE3 source contract differs from network issuance boundary"));
                }
            }
        }
        Ok(())
    }

    /// Compact consumption record for the signed EXEC reservation after its budget row retires.
    pub fn moe3_consumed_slot(&self, reservation: Hash64) -> Result<Option<(Hash64, u64)>, PalwStateV2Error> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        winner_permit::permit(route, reservation).map_err(PalwStateV2Error::DeltaMismatch)
    }

    pub fn moe3_issued_funding(&self, claim: Hash64) -> Option<IssuedFunding> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(b'U', claim.as_byte_slice()))
    }

    /// Diagnostics for v5 custody on the exact selected state. The safe
    /// frontier is checked independently from later authenticated Finals.
    pub fn moe3_deferred_award_status(&self, claim: Hash64) -> Result<Option<serde_json::Value>, &'static str> {
        self.moe3_deferred_award_status_checked(claim, |_, _| None)
    }

    /// Scheduling only. An absent or orphaned prior Original cannot be
    /// assumed failed, and the certificate is not a maturity receipt.
    pub fn moe3_follow_on_resolved(&self, claim: Hash64) -> std::io::Result<bool> {
        if self.qf1_original_receipt(claim).is_none() { return Ok(false); }
        if self.qf1_first_refutation(claim).is_some() || self.qf1_expired_hold(claim).is_some() {
            return Ok(true);
        }
        let Some(source) = self.gc2_original_source(claim)? else { return Ok(false) };
        let Some(receipt) = self.gc2_selected_certification_receipt(source.subject.work_key)? else { return Ok(false) };
        Ok(receipt.original == claim && receipt.attempt == source.subject.attempt
            && receipt.execution_anchor == source.work.execution_anchor)
    }

    pub fn moe3_deferred_award_status_with_history(
        &self, claim: Hash64, is_chain_ancestor: impl FnMut(Hash64, Hash64) -> bool,
    ) -> Result<Option<serde_json::Value>, &'static str> {
        let mut history = is_chain_ancestor;
        self.moe3_deferred_award_status_checked(claim, |low, high| Some(history(low, high)))
    }

    /// None means the ancestry could not be read. A partial depth is never
    /// reported as selected evidence, even when a different check also fails.
    pub fn moe3_deferred_award_status_checked(
        &self, claim: Hash64, mut history: impl FnMut(Hash64, Hash64) -> Option<bool>,
    ) -> Result<Option<serde_json::Value>, &'static str> {
        let Some(view)=self.moe3_deferred_custody_view(claim).map_err(|error|match error {
            PalwStateV2Error::DeltaMismatch(why)=>why,
            _=>"invalid deferred custody view",
        })? else{return Ok(None)};
        let route=self.kernel_route.as_ref().ok_or("missing deferred custody state")?;
        let raw=route.aux.get(&(TABLE,row(b'L',claim.as_byte_slice()))).ok_or("missing deferred custody row")?;
        let locked=LockedAward::decode_bounded(raw,raw.len())?;
        let receipt=self.moe3_award_receipt(claim).ok_or("missing deferred award receipt")?;
        let terms=super::qf1_terminal_court::deferred_award_contract(route,claim).ok_or("missing deferred award policy")?;
        let gc2_pending=view.phase==DeferredCustodyPhase::Locked && maturity::gc2_maturity_pending(self,self,claim)?;
        let origin = if view.phase == DeferredCustodyPhase::Locked && !gc2_pending {
            let row = self.qf1_g14_final_position(claim)?;
            if row.subject != locked.subject || row.blue > locked.award_blue || row.daa > locked.award_daa {
                return Err("G14 Final does not precede its award");
            }
            Some(row)
        } else { None };
        let mut unavailable = false;
        let (readiness, g14_search) = if view.phase==DeferredCustodyPhase::Locked && !gc2_pending {
            self.deferred_economic_readiness(claim, &receipt, &locked, terms.economic_depth, |low, high| {
                history(low, high).unwrap_or_else(|| { unavailable = true; false })
            })?
        } else { (None, None) };
        let incomplete = g14_search.is_some() && readiness.is_none();
        let readiness = readiness.filter(|_| !unavailable);
        // Count only selected, originally eligible later Finals. Loss of
        // ancestry, a held Court or a terminal custody row is not zero work.
        let mut quantity = if let Some(r) = &readiness
            && r.court_ready && r.required != 0 && view.worker_forfeiture.is_none()
        {
            Some(super::confirmation_quantity::ConfirmationQuantity::g14(r.required, r.later_anchors))
        } else { None };
        let mut status=serde_json::json!({
            "custody":view.phase.as_str(),
            "confirmationQuantity":null,
            "confirmationContext":null,
            "awardDaa":locked.award_daa,
            "awardBlue":locked.award_blue,
            "g14FinalPosition":origin.map(|row| serde_json::json!({
                "ordinal":row.ordinal.to_string(),"block":row.block,"daa":row.daa.to_string(),"blue":row.blue.to_string()
            })),
            "fundedRewardSompi":receipt.coinbase,
            "outputRemainderSompi":locked.output_remainder,
            "courtReady":readiness.as_ref().map(|r|r.court_ready),
            "safeFrontierCoversAward":readiness.as_ref().map(|r|r.frontier_covers_award),
            "eligibleLaterAnchorsUpToRequired":readiness.as_ref().map(|r|r.later_anchors),
            "requiredLaterAnchors":if gc2_pending {None}else{Some(terms.economic_depth)},
            "economicConditionsMet":if gc2_pending {Some(false)}else{readiness.as_ref().map(|r|r.ready())},
            "economicPendingReason":if gc2_pending {Some("gc2-selected-confirmation-unavailable")}else if unavailable {Some("selected-ancestry-unavailable")}
                else if incomplete {Some("g14-selected-search-incomplete")}else{None},
            "maturityCommitted":view.maturity.is_some(),
            "marketTerminated":view.market_terminal.is_some(),
            "serviceDebitSompi":view.service.map_or(0,|debit|debit.debit),
            "marketReserveDebitSompi":view.market_reserve.map_or(0,|debit|debit.debit),
            "expiryBurnSompi":view.expiry_burn.map_or(0,|debit|debit.debit),
            "workerForfeitBurnSompi":view.worker_forfeiture.map_or(0,|loss|loss.worker_burned),
            "retainedCustodySompi":view.remainder.map_or(0,|(_,amount)|amount),
            // The remaining source is still constrained; any issued POSITION
            // or funded service queue has its own availability rules.
            "spendable":false,
        });
        if let Some(mut search) = g14_search {
            if unavailable {
                search["scanComplete"] = false.into();
            }
            status["g14ConfirmationSearch"] = search;
        }
        if let Some(source)=self.gc2_original_source(claim).map_err(|_|"invalid GC2 status Original")?
            && crate::palw_gc2::registration::funds_court_fault(source.version) {
            let manifest=self.gc2_protocol_manifest().map_err(|_|"invalid GC2 status profile")?.ok_or("missing GC2 status profile")?;
            let point=self.last_point().ok_or("missing selected GC2 status point")?;
            let own=self.gc2_selected_certification_receipt(source.subject.work_key).map_err(|_|"invalid GC2 status certificate")?;
            let fault=self.gc2_consensus_fault_receipt(source.work.protocol_profile).map_err(|_|"invalid GC2 status fault")?.is_some();
            if own.is_some_and(|r| r.original != claim || r.attempt != source.subject.attempt
                || r.execution_anchor != source.work.execution_anchor) {
                return Err("GC2 award certificate does not match Original");
            }
            let court=self.qf1_v5_release_court_ready(claim,point.daa_score)?
                && self.qf1_confirmation_clear(claim).map_err(|_| "invalid GC2 confirmation Court")?;
            let issued=route.aux.get(&(TABLE,maturity_receipt::claim_key(maturity_receipt::MATURE,claim)))
                .map(|raw|gc2_settlement::Record::read_verified(route,claim,raw)).transpose()?;
            let proof=issued.as_ref().map(|r|r.confirmed());
            // Only a committed cursor at the end of a native sweep indicates
            // that the bounded search ran and did not issue a receipt. A new,
            // empty search and a partially examined history are distinct.
            let search = if proof.is_none() && !fault && court && own.is_some() && view.phase == DeferredCustodyPhase::Locked {
                gc2_discovery::search_status(route, claim, receipt.block, source.work.protocol_profile,
                    terms.economic_depth, manifest.maturity, (source.work.genesis_hash,source.open_daa))?
            } else { None };
            // Do not infer Work from the cursor length. Only a complete
            // selected sweep with still-live original certificates can
            // provide a planning amount. A paid award has no further demand.
            let selected = if search.is_some()
                && view.worker_forfeiture.is_none()
            {
                self.moe3_follow_on_estimate(claim, &[]).map_err(|_| "invalid selected GC2 follow-on quantity")?
                    .map(|estimate| estimate.confirmation_quantity())
            } else { None };
            quantity = selected;
            status["confirmationSearch"] = serde_json::json!(search);
            status["originalContractVersion"] = source.version.into();
            let reason=if view.worker_forfeiture.is_some(){Some("worker-forfeited")}
                else if fault{Some("gc2-profile-court-fault")}
                else if proof.is_some(){None}
                else if own.is_none(){Some("gc2-own-gate-c-missing")}
                else if !court{Some("gc2-court-pending")}
                else{Some("gc2-awaiting-selected-confirmation")};
            status["courtReady"]=court.into();
            status["requiredLaterAnchors"]=manifest.confirmation_depth.into();
            status["eligibleLaterAnchorsUpToRequired"]=serde_json::json!(proof.map(|p|p.depth));
            status["economicConditionsMet"]=serde_json::json!(if fault||view.worker_forfeiture.is_some(){Some(false)}else if proof.is_some(){Some(true)}else if !court||own.is_none(){Some(false)}else{None});
            status["economicPendingReason"]=serde_json::json!(reason);
            status["gc2Confirmation"]=serde_json::json!({"selectedPoint":point.block,"ownCertificate":own.map(|v|v.certificate),
                "requiredWorkLeHex":Hash64::from_bytes(manifest.confirmation_work_le),
                "committedWorkLeHex":proof.map(|p|Hash64::from_bytes(p.total)),"committedDepth":proof.map(|p|p.depth),
                "settlementParent":proof.map(|p|p.selected_parent),"profileFault":fault});
        }
        if let Some(observed) = quantity {
            let parent = self.last_point().ok_or("missing selected confirmation point")?.block;
            if let Some(context) = self.moe3_confirmation_context(claim, parent)
                .map_err(|_| "invalid selected confirmation context")?
            {
                if observed.work.is_some() != context.gc2.is_some() {
                    return Err("confirmation quantity differs from original award contract");
                }
                status["confirmationContext"] = serde_json::json!(context);
                status["confirmationQuantity"] = serde_json::json!(observed);
            }
        }
        Ok(Some(status))
    }

    /// Branch-qualified readiness for diagnostics and the future atomic settlement plan.
    /// Caller validates the retained terms, receipt and custody opening at this state.
    pub(super) fn deferred_economic_readiness(
        &self, claim: Hash64, receipt: &AwardReceipt, locked: &LockedAward, required: u64,
        mut is_chain_ancestor: impl FnMut(Hash64, Hash64) -> bool,
    ) -> Result<(Option<DeferredEconomicReadiness>, Option<serde_json::Value>), &'static str> {
        let tip = self.last_point().ok_or("missing deferred award selected point")?;
        let daa = tip.daa_score;
        let covers_award = frontier_covers_award(receipt.block, locked.award_blue, self.safe_frontier(), tip.block, &mut is_chain_ancestor);
        let court_ready = self.qf1_v5_release_court_ready(claim, daa)?;
        let mut selected = |row: &super::qf1_terminal_court::EconomicAnchorRow| {
            row.claim != claim && row.block != receipt.block && row.blue <= tip.blue_score && row.daa >= locked.award_daa
                && is_chain_ancestor(receipt.block, row.block)
                && (row.block == tip.block || is_chain_ancestor(row.block, tip.block))
        };
        let readiness = |later_anchors| DeferredEconomicReadiness {
            court_ready, frontier_covers_award: covers_award, later_anchors, required,
        };
        if let Some(scan) = maturity_progress::observe_g14(self, claim, receipt, locked, required, &mut selected)? {
            return Ok((scan.depth.map(readiness), Some(scan.progress)));
        }
        // Historical contracts without an activated maturity cursor.
        let depth = self.qf1_selected_anchor_depth(locked.award_blue, daa, required, selected)?;
        Ok((Some(readiness(depth)), None))
    }

    pub fn moe3_award_receipt(&self, claim: Hash64) -> Option<AwardReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(b'r', claim.as_byte_slice()))
    }

    /// A damaged award or orphaned custody record cannot reopen an unissued
    /// purchase after a branch switch. Immediate awards may have no lock.
    pub(super) fn confirmation_award(&self, claim: Hash64) -> std::io::Result<Option<AwardReceipt>> {
        use std::io::ErrorKind::InvalidData;
        let route = self.kernel_route.as_ref().ok_or(InvalidData)?;
        let key = |kind| (TABLE, row(kind, claim.as_byte_slice()));
        if let Some(raw) = route.aux.get(&key(b'r')) {
            return borsh::from_slice(raw).map(Some).map_err(|_| InvalidData.into());
        }
        if route.aux.contains_key(&key(b'U')) || route.aux.contains_key(&key(b'L')) {
            return Err(InvalidData.into());
        }
        Ok(None)
    }

    /// Reopen every reverse owner of a locked award on this selected state.
    /// GC2 uses its full attempt key, even when the container label survives.
    pub(super) fn confirmation_owners_match(
        &self, claim: Hash64, award: &AwardReceipt, funding: &IssuedFunding,
    ) -> std::io::Result<bool> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        for key in [row(b's', award.source.as_byte_slice()), funding_owner_key(funding.outpoint)] {
            if route.aux_row::<Hash64>(TABLE, &key) != Some(claim) { return Ok(false); }
        }
        self.award_owns_consumption_at(claim, &funding.attempt, award.work, |source| Moe2AwardReference {
            claim, attempt: funding.attempt, close: source.work.execution_anchor, slot: source.work.exec_slot,
            reservation: award.reservation,
        })
    }

    pub fn moe3_position_atoms(&self, model: Hash64, miner: PalwBondKeyV2) -> u128 {
        self.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, &position(model, miner))).unwrap_or_default()
    }

    /// Work with an issued EXEC right. All identities are read from the same
    /// post-award journal, including after an imported native snapshot.
    pub fn winner_exec_credit(&self, work: Hash64) -> Option<(AwardReceipt, Hash64, u64)> {
        self.kernel_route.as_ref()?.issued_exec_credit(work)
    }

    pub fn moe3_work_consumed(&self, work: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(b'w', work.as_byte_slice()))))
    }

    /// Inspect an award's two selected consumption owners (used by the paid
    /// builder, Studio and the four-node award report). Only old contracts use
    /// their 32-byte attempt row; mere presence never proves ownership.
    pub fn moe3_award_owns_consumption(&self, reference: Moe2AwardReference, work: Hash64) -> std::io::Result<bool> {
        self.award_owns_consumption_at(reference.claim, &reference.attempt, work, |_| reference)
    }

    /// Some readers have an external slot nomination; the archive has only
    /// the award and its container label. In that case the slot must come from
    /// the authenticated Original. Both paths use the same paid work owners.
    fn award_owns_consumption_at(
        &self, claim: Hash64, attempt: &[u8; 32], work: Hash64,
        gc2_reference: impl FnOnce(&super::gc2_original_receipt::OriginalSource) -> Moe2AwardReference,
    ) -> std::io::Result<bool> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        let owner = |k| -> std::io::Result<Option<Hash64>> {
            route.aux.get(&(TABLE, k)).map(|raw| borsh::from_slice(raw)).transpose()
        };
        if owner(row(b'w', work.as_byte_slice()))? != Some(claim) { return Ok(false); }
        match super::gc2_original_receipt::read_source(route, claim)? {
            Some(source) => super::gc2_original_receipt::consumption_matches_source(route, &source, gc2_reference(&source), work),
            None => Ok(owner(row(b'a', attempt))? == Some(claim)),
        }
    }

    /// Selected ledger facts for a GC2 monetary award. Own certification and
    /// economic release are distinct. No archive, elapsed-time or legacy
    /// maturity evidence is sufficient for finality.
    pub fn moe3_gc2_award_observation(&self, claim: Hash64) -> Result<Option<serde_json::Value>, &'static str> {
        let source = self.gc2_original_source(claim).map_err(|_| "invalid GC2 reward Original")?;
        let Some(award) = self.confirmation_award(claim).map_err(|_| "invalid or orphaned award receipt")? else { return Ok(None) };
        let Some(source) = source else { return Ok(None) };
        let job = Moe2AwardReference { claim, close: source.work.execution_anchor, slot: source.work.exec_slot,
            attempt: crate::palw_gc2::container_attempt_label(source.subject.attempt), reservation: source.reservation };
        if award.reservation != job.reservation || !self.moe3_award_owns_consumption(job,award.work)
            .map_err(|_| "invalid GC2 reward owners")? { return Err("GC2 award has no matching consumption"); }
        let cert = self.gc2_selected_certification_receipt(source.subject.work_key)
            .map_err(|_| "invalid selected GC2 reward certificate")?;
        let own = cert.filter(|r| r.original == claim && r.attempt == source.subject.attempt
            && r.execution_anchor == job.close);
        let view = self.moe3_deferred_custody_view(claim).map_err(|_| "invalid GC2 reward custody")?;
        let route = self.kernel_route.as_ref().ok_or("missing GC2 reward ledger")?;
        // The Court may already have ruled before the bounded one-Claim
        // sweep reaches this award. A ruling alone proves no money was burnt.
        let refuted = super::qf1_terminal_court::checked_first_refutation(route, claim)?.is_some();
        let immediate = if source.version == crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
            if own.is_none() || view.is_some() { return Err("Minimal award differs from its selected contract"); }
            let (custody, daa, bound) = immediate_custody::ImmediateCustody::open(self, claim, &award)?;
            Some(custody.observation(&award, daa, bound.quote.issued_sompi))
        } else { None };
        let status = match view.as_ref().map(|v| v.phase) {
            None if immediate.is_some() && award.market_terminal.is_none() => "matured",
            None if immediate.is_some() && award.gross_atoms > 0 => "marketFilled",
            None if immediate.is_some() => "marketExpired",
            Some(DeferredCustodyPhase::WorkerForfeited) => "workerForfeited",
            Some(DeferredCustodyPhase::Locked) if refuted => "courtRefuted",
            Some(DeferredCustodyPhase::Locked) if own.is_some() => "certifiedImmature",
            Some(DeferredCustodyPhase::Locked) if cert.is_none() => "awaitingGateC",
            Some(DeferredCustodyPhase::Matured) => "matured",
            Some(DeferredCustodyPhase::MarketFilled) => "marketFilled",
            Some(DeferredCustodyPhase::MarketExpiredV2) => "marketExpired",
            Some(DeferredCustodyPhase::MarketRetainedV1) => "marketRetained",
            _ => "unavailable",
        };
        let retention = self.last_point().map(|p| self.gc2_trace_retention(claim, p.daa_score))
            .transpose().map_err(|_| "invalid GC2 TRACE retention")?.flatten();
        let mut facts = serde_json::json!({ "status": status, "certificateId": own.map(|r|r.certificate),
            "traceRetention": retention,
            "workerBurnedSompi": view.and_then(|v|v.worker_forfeiture).map(|loss|loss.worker_burned.to_string()) });
        if let Some(custody) = immediate {
            facts["minimalIssuance"] = custody;
        }
        Ok(Some(facts))
    }

    pub fn moe3_attempt_consumed(&self, attempt: &[u8; 32]) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(b'a', attempt))))
    }
}


/// The count precedes the seat vector in the canonical Borsh frame. Bound it
/// before allocation just as the roster verifier does on the funding path.
pub(crate) fn decode_service_plan(
    period: u64, bytes: &[u8],
) -> std::io::Result<(Hash64, crate::palw_tb1::mad2_admission::service::Plan)> {
    use crate::palw_tb1::mad2_admission::service::{Plan, MAX_SEATS};
    use std::io::{Error, ErrorKind};
    const FIXED: usize = 64 + 64 + 8 + 4;
    let bad = || Error::new(ErrorKind::InvalidData, "invalid MOE3 period service plan");
    let count = bytes.get(FIXED - 4..FIXED).and_then(|field| field.try_into().ok())
        .map(u32::from_le_bytes).ok_or_else(bad)? as usize;
    if !(1..=MAX_SEATS).contains(&count) || bytes.len() != FIXED + count * 64 { return Err(bad()); }
    let (authority, plan): (Hash64, Plan) = borsh::from_slice(bytes)?;
    if plan.period != period || plan.payees.iter().any(|payee| *payee == Hash64::default()) { return Err(bad()); }
    Ok((authority, plan))
}

pub(crate) const RETRY: &[u8] = b"MOE3/retry/v1";

#[derive(Clone, Debug, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(crate) struct PendingMarket {
    claim: Hash64,
    source_root: Hash64,
    reservation_digest: Hash64,
    reservation_bytes: Vec<u8>,
    offer: crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote,
    anchor: MarketAmounts,
}

impl PendingMarket {
    pub(crate) fn claim(&self) -> Hash64 { self.claim }

    /// An expired or stopped order must authenticate the same source as a fill.
    /// Otherwise a damaged checkpoint could turn an unrelated reservation into unused cash.
    pub(crate) fn checked_source(&self, receipt: &AwardReceipt) -> Result<ReservationBook, &'static str> {
        receipt.check_conservation()?;
        if receipt.market_terminal.is_some() || receipt.model != self.offer.model
            || receipt.deadline != self.offer.deadline || self.offer.valid_from > self.offer.deadline {
            return Err("MOE3 retry differs from the original award or signed window");
        }
        let mut book = ReservationBook::default();
        book.restore_source(receipt.source, self.source_root, self.reservation_digest, &self.reservation_bytes)
            .map_err(|_| "MOE3 pending source commitment differs")?;
        let reservation = book.get(receipt.source).ok_or("MOE3 pending source absent")?;
        let allocation = reservation.allocation();
        let budget = allocation.models.get(&receipt.model).ok_or("MOE3 pending model absent")?;
        if allocation.models.len() != 1 || reservation.coinbase() != u128::from(receipt.coinbase)
            || allocation.verification != u128::from(receipt.panel) || allocation.bft != u128::from(receipt.bft)
            || budget.purchase() != u128::from(receipt.purchase) || budget.lp_leg() != u128::from(receipt.lp_cash) {
            return Err("MOE3 retry allocation differs from its authenticated award");
        }
        Ok(book)
    }
}

fn market_quote(
    reservation: &crate::palw_model_market_v1::moe3::reservation::SourceReservation,
    offer: &crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote,
    anchor: &MarketAmounts, live: &MarketAmounts, retry_capacity: bool,
) -> Result<Option<crate::palw_model_market_v1::moe3::MarketQuote>, PalwStateV2Error> {
    use crate::palw_model_market_v1::moe3::{Refusal, reservation::ReservationError};
    match reservation.quote_signed(offer, anchor, live) {
        Ok(quote) => Ok(Some(quote)),
        Err(ReservationError::Accounting(Refusal::OutsideQuote | Refusal::LiquidityDust)) => Ok(None),
        // A sound live market can lack headroom for this particular purchase. An invalid
        // source or live reserve must still fail, even if its first symptom was overflow.
        Err(ReservationError::Accounting(Refusal::Overflow))
            if retry_capacity && anchor.effective_reserve().is_ok() && live.effective_reserve().is_ok() => Ok(None),
        Err(_) => Err(PalwStateV2Error::DeltaMismatch("invalid MOE3 reserve or quote")),
    }
}

/// A source funds at most one market retry, on the very next selected block.
/// Execute after governance and Court transitions so neither a stop nor an
/// opening review can be overtaken by previously reserved market spending.
pub(super) fn retry_market(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let Some(raw) = builder.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, RETRY.to_vec()))) else { return Ok(()) };
    let pending: PendingMarket = borsh::from_slice(raw).map_err(|_| bad("corrupt MOE3 pending market"))?;
    let mut receipt = builder.state.moe3_award_receipt(pending.claim).ok_or(bad("MOE3 pending award absent"))?;
    let book = pending.checked_source(&receipt).map_err(bad)?;
    let mut quote = None;
    if (pending.offer.valid_from..=pending.offer.deadline).contains(&point.daa_score) && builder.state.market_retry_authorized(pending.claim, &receipt, point.daa_score, builder.extras.current_protocol_cut)?
        && builder.state.qf1_award_court_ready(pending.claim, point.daa_score)
    {
        let reservation = book.get(receipt.source).ok_or(bad("MOE3 pending source absent"))?;
        let market = builder.state.moe3_market(receipt.model).ok_or(bad("MOE3 pending market absent"))?;
        quote = market_quote(reservation, &pending.offer, &pending.anchor, &market, false)?;
    }
    if let Some(trade) = quote {
        install_market(builder, pending.claim, point.block, &mut receipt, trade)?;
    } else {
        receipt.market_terminal = Some(point.block);
        receipt.unallocated_cash = receipt.purchase.checked_add(receipt.lp_cash).ok_or(bad("MOE3 unused market amount overflow"))?;
    }
    receipt.check_conservation().map_err(bad)?;
    builder.write_kernel_row_encoded_v1(TABLE, &row(b'r', pending.claim.as_byte_slice()), Some(&receipt))?;
    builder.write_kernel_row(TABLE, RETRY.to_vec(), None)
}

#[derive(Clone)]
pub struct Award {
    source: Hash64,
    subject: Fow1CertificationSubjectV1,
    slot: Moe2ExecSlot,
    anchor_market: MarketAmounts,
    source_sompi: u64,
    funding: crate::tx::TransactionOutpoint,
    output_value: u64,
    expiry_burn: bool,
    panel: Vec<(PalwBondKeyV2, u64)>,
    review: Option<super::minimal_review_fee::MinimalReviewRewardQuoteV1>,
    minimal_proof: Option<gc2_confirmation::MinimalRewardSourceProofV1>,
}

impl Award {
    /// The block owner checks the exact worker subsidy destination, ordinary
    /// coinbase outputs and quote anchor header. Work includes the winning
    /// ticket, public Readout and authenticated PANEL directions.
    pub fn from_work(
        parent: &PalwChainStateV2, anchor: &PalwChainStateV2, slot: Moe2ExecSlot,
        source_sompi: u64, funding: crate::tx::TransactionOutpoint, output_value: u64, expiry_burn: bool, work: &CertifiedQf1Work<'_>, protocol_cut: Option<u64>,
        minimal_proof: Option<&gc2_confirmation::MinimalRewardSourceProofV1>,
    ) -> Result<Self, &'static str> {
        let subject = work.certification_subject();
        let source = parent.last_point().ok_or("MOE3 source absent")?;
        let review = parent.minimal_review_reward_quote(subject.source.claim, source_sompi)
            .map_err(|_| "minimal award awaits its exact native fee and CCU settlement")?;
        let issued = review.as_ref().map_or(source_sompi, |q| q.issued_sompi);
        match (review.as_ref(),minimal_proof) {
            (Some(_),Some(proof))=>proof.check_source(parent,&subject.source,proof.issuance_daa())
                .map_err(|_|"minimal award lacks authenticated pre-issuance maturity")?,
            (None,None)=>(),
            _=>return Err("minimal maturity proof differs from original contract version"),
        }
        if slot.quote.plan != crate::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms
            || subject.class != slot.quote.model || subject.work != work.key()
            || work.registered_readout().0 != source.block
            || anchor.last_point().is_none_or(|p| p.block != slot.quote.quote_anchor
                || !anchor.model_mining_authorized_at_cut(subject.class, p.daa_score, protocol_cut))
            || !parent.paid_work_authorized(&subject, source.daa_score, protocol_cut)
            || source_sompi == 0 || issued > output_value || (review.is_none() && source_sompi > source.subsidy) || source_sompi > slot.quote.limits.max_reward
        {
            return Err("MOE3 award differs from its signed source or quote");
        }
        subject.source.check_execution_slot(subject.source.claim, subject.source.attempt, &slot)?;
        let panel_total = source_legs(source_sompi.into()).0 as u64;
        let panel = if review.is_some() || panel_total == 0 { Vec::new() } else {
            let seats = work.panel_reward_bonds(parent)?;
            if seats.is_empty() { return Err("missing MOE3 approved Panel seats"); }
            crate::palw_model_market_v1::moe3::service_payments(&seats, panel_total).collect()
        };
        Ok(Self { source: source.block, subject, slot, source_sompi, funding, output_value, expiry_burn, panel, review, minimal_proof:minimal_proof.cloned(),
            anchor_market: anchor.moe3_market(subject.class).ok_or("missing MOE3 price anchor")? })
    }
}

/// The unassigned BFT leg stays in the source remainder. A missing owner
/// cannot validate a plan, including one naming the empty receipt sentinel.
fn service_owner(
    autonomous: bool,
    enrolled: Option<Hash64>,
    planned: Option<Hash64>,
) -> Result<Hash64, PalwStateV2Error> {
    match (enrolled, planned) {
        (None, None) if autonomous => Ok(Hash64::default()),
        (None, _) => Err(PalwStateV2Error::DeltaMismatch("MOE3 BFT service owner absent")),
        (Some(owner), Some(plan)) if owner != plan => {
            Err(PalwStateV2Error::DeltaMismatch("MOE3 service plan differs from source authority"))
        }
        (Some(owner), _) => Ok(owner),
    }
}

/// The original period plan was authenticated when it entered the
/// selected ledger. A rotation between that decision and the T12 cut
/// cannot redirect its money to the successor. This is a payee lookup,
/// never an authority for a new decision.
fn source_service_owner(
    parent: &PalwChainStateV2,
    migrated: bool,
    genesis_autonomous: bool,
    source_daa: u64,
    enrolled: Option<Hash64>,
    planned: Option<Hash64>,
) -> Result<Hash64, PalwStateV2Error> {
    if migrated && let (Some(current), Some(original)) = (enrolled, planned)
        && current != original && original != Hash64::default()
        && let Some((generation, _, _, until)) = parent.mad2_generation(original)
        && source_daa < until
        && parent.mad2_generation(current).is_some_and(|(next, _, _, _)| generation < next)
    {
        return Ok(original);
    }
    service_owner(migrated || genesis_autonomous, enrolled, planned)
}

pub(super) fn apply(
    builder: &mut TransitionBuilder<'_>, parent: &PalwChainStateV2, point: &PalwBlockContextV2, award: Award,
) -> Result<(), PalwStateV2Error> {
    use super::palw_bond_budget_fold_v1::PalwBudgetGrowthV1;
    use crate::palw_settlement_liability_v1::{palw_settlement_liability_sourced_v1, PalwSettlementTermsSourcedV1};
    let bad = PalwStateV2Error::DeltaMismatch;
    let subject = award.subject;
    let reference = subject.source;
    let model = subject.class;
    let work = subject.work;
    let c = award.source_sompi;
    let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
    let issued = award.review.as_ref().map_or(c,|q|q.issued_sompi);
    let daa = point.daa_score;
    let slot = award.slot;
    // Parent evidence and the mutable fold's current state are independent
    // reads, even for equal claims. Neither may reuse the other's approval.
    parent.with_final_reads(|| {
        if parent.minimal_review_reward_quote(reference.claim,c).map_err(|_|bad("minimal award fee settlement unavailable"))? != award.review {
            return Err(bad("minimal award changes its native nominal or actual issuance"));
        }
        match (&award.review,&award.minimal_proof) {
            (Some(_),Some(proof))=>proof.check_source(parent,&reference,daa).map_err(|_|bad("minimal issuance maturity proof changed"))?,
            (None,None)=>(),
            _=>return Err(bad("minimal issuance proof or contract missing")),
        }
        Ok(())
    })?;
    let gc2_attempt = builder.state.with_final_reads(|| {
        if builder.state.minimal_review_reward_quote(reference.claim,c).map_err(|_|bad("minimal award fee settlement changed"))? != award.review {
            return Err(bad("minimal award changes its native nominal or actual issuance"));
        }
        let gc2_attempt = builder.state.gc2_final_attempt_for(reference).map_err(|_| bad("invalid GC2 award source"))?;
        let gc2_consumed = gc2_attempt.map(|attempt| builder.state.gc2_consumed_attempt_work(attempt))
            .transpose().map_err(|_| bad("invalid GC2 consumed attempt"))?.flatten().is_some();
        if !builder.extras.private_common_admission || parent.last_point().map(|p| p.block) != Some(award.source)
            || !builder.state.paid_work_authorized(&subject, daa, builder.extras.current_protocol_cut)
            || !builder.state.qf1_award_court_ready(reference.claim, daa)
            || builder.state.private_moe2_exec_settlement(&reference.claim).is_some()
            || gc2_consumed || (gc2_attempt.is_none() && builder.state.private_moe2_attempt_work(&reference.attempt).is_some())
            || builder.state.private_moe2_work_claim(&work).is_some()
        { return Err(bad("MOE3 award is unavailable on the selected branch")); }
        Ok(gc2_attempt)
    })?;
    let route = builder.state.kernel_route.as_ref().ok_or(bad("missing MOE3 ledger"))?;
    let claim = row(b'r', reference.claim.as_byte_slice());
    let uses = [Some(row(b's', award.source.as_byte_slice())), Some(row(b'w', work.as_byte_slice())),
        gc2_attempt.is_none().then(|| row(b'a', &reference.attempt))];
    if std::iter::once(&claim).chain(uses.iter().flatten()).any(|k| route.aux.contains_key(&(TABLE, k.clone()))) {
        return Err(bad("MOE3 source, right or work already settled"));
    }
    let funds = reference.parent_reservation(parent, daa).map_err(bad)?;
    let live = reference.parent_reservation(&builder.state, daa).map_err(bad)?;
    if !super::private_moe2_settlement::same_exec_reservation(funds, live) || funds.model.map(|p| p.0) != Some(model) || funds.bond != slot.quote.funding_bond {
        return Err(bad("MOE3 slot funding changed"));
    }
    // Original admission writes this descriptor only for a funded, ticket-qualified
    // HEX64 registration. Its policy was fixed at the EXEC close.
    let qualified = winner_permit::qualified(route, reference.claim);
    if qualified {
        let owns = match funds.origin {
            crate::palw_bond_budget_v1::PalwBudgetOriginV1::FastExecBound { offer, .. } =>
                builder.state.check_fast_job_court_owner(offer, reference.reservation, reference.claim)
                    .map_err(|_| bad("invalid native Fast Job Court ownership"))?,
            _ => builder.state.winner_court_owned_by(slot.quote.deadline, reference.reservation, reference.claim).map_err(bad)?,
        };
        if !owns { return Err(bad("winner award requires ownership of its original signed slot")); }
    }
    let subject_id = Hash64::from_bytes(*subject.id());
    let deferred = if award.review.is_some() { None } else {
        let saved=parent.qf1_deferred_award_ready(reference.claim, subject_id, daa).map_err(bad)?;
        if builder.state.qf1_deferred_award_ready(reference.claim, subject_id, daa).map_err(bad)? != saved {
            return Err(bad("deferred award eligibility changed since the selected parent"));
        }
        saved
    };
    let payment = subject.certified_payment(parent, builder.params, daa).ok_or(bad("missing MOE3 Final or Gate C"))?;
    if subject.certified_payment(&builder.state, builder.params, daa) != Some(payment) {
        return Err(bad("MOE3 certified payment changed"));
    }
    let horizon = payment.minimum_liability_until();
    let immediate = deferred.is_none();
    let vest_until = if immediate { None } else {
        Some(horizon.checked_add(1).ok_or(bad("deferred award liability horizon overflow"))?)
    };
    let release = Moe2WorkerRelease { reward: c, miner_now: 0, panel_now: if immediate && award.review.is_none() { source_legs(c.into()).0 as u64 } else { 0 }, vest_until,
        liability_until: horizon, signed_hard_deadline: slot.quote.deadline, material_ttl_until: horizon,
        retire_not_before: horizon };
    payment.check_release(daa, &release, immediate).map_err(bad)?;
    if immediate && award.review.is_none() {
        for s in [parent, &builder.state] {
            payment.check_anchor_maturity(s, daa, builder.params.window_court(), super::palw_settled_anchor_depth_v1(builder.extras)).map_err(bad)?;
        }
    }
    let (bond_collateral, other_live_liability, bond_locked_until) = builder.state.bond_liability_terms_v1(&funds.bond, funds.liability_sompi);
    let policy = &builder.params.bond_budget().ok_or(bad("MOE3 budget absent"))?.policy;
    palw_settlement_liability_sourced_v1(&PalwSettlementTermsSourcedV1 {
        reserved_reward: Ok(funds.reserved.reward_sompi), consumed_reward: Ok(funds.consumed.reward_sompi),
        draw: issued, payment: issued, paid_now: if immediate { issued } else { 0 }, exported_before: Ok(funds.consumed.reward_sompi),
        export_cap: Ok(crate::palw_bond_budget_v1::palw_bond_budget_export_cap_v1(policy, funds.liability_sompi)),
        liability_sompi: Ok(funds.liability_sompi), bond_collateral, other_live_liability, bond_locked_until,
        liability_until: Ok(horizon), signed_hard_deadline: Ok(slot.quote.deadline), material_ttl_until: Ok(horizon),
        vest_until, retire_not_before: Ok(horizon), now: daa,
    }).map_err(|_| bad("MOE3 liability insufficient"))?;
    let mut book = ReservationBook::default();
    match award.review.as_ref(){
        Some(q)=>book.reserve_minimal_review(parent,q,model),
        None=>book.reserve(parent,c.into(),&[(model,1)],None),
    }.map_err(|_|bad("MOE3 source reservation refused"))?;
    let reservation = book.get(award.source).ok_or(bad("MOE3 source missing"))?;
    let market = builder.state.moe3_market(model).ok_or(bad("MOE3 market missing"))?;
    if award.expiry_burn && daa > slot.quote.deadline {
        return Err(bad("MOE3 award arrived after its signed deadline"));
    }
    let quote = if !immediate || (award.expiry_burn && daa < slot.quote.valid_from) {
        None
    } else {
        market_quote(reservation, &slot.quote, &award.anchor_market, &market, award.expiry_burn)?
    };
    let allocation = reservation.allocation();
    let budget = allocation.models[&model];
    // Service ownership and payment terms belong to the same source cut.
    let source_bound = builder.extras.current_protocol_cut.is_some_and(|cut| daa >= cut);
    if !immediate && !source_bound {
        return Err(bad("deferred MOE3 award requires bound issuance"));
    }
    let authority_state = if source_bound { parent } else { &builder.state };
    let enrolled = authority_state.mad2_admission_authority().map(|authority| authority.block);
    let source_daa = parent.last_point().ok_or(bad("MOE3 service source missing"))?.daa_score;
    let policy = builder.extras.bmr1_policy.filter(|p| source_daa >= p.from_daa);
    let period = match policy {
        Some(p) => p.period(source_daa).ok_or(bad("invalid BMR1 service period"))?,
        None => source_daa / crate::palw_tb1::mad2_admission::service::PERIOD_DAA,
    };
    let service = parent.read_bmr1_service_plan(policy, period)?;
    let bft_authority = source_service_owner(
        parent,
        builder.extras.t12_model_authority_cut.is_some_and(|cut| source_daa >= cut),
        builder.extras.autonomous_genesis_models.is_some()
            && builder.extras.current_protocol_cut.is_some_and(|cut| source_daa >= cut),
        source_daa,
        enrolled,
        service.as_ref().map(|(owner, _)| *owner),
    )?;
    let mut receipt = AwardReceipt { source: award.source, block: point.block, work, model, reservation: reference.reservation,
        miner: payment.miner, coinbase: c, purchase: budget.purchase() as u64, lp_cash: budget.lp_leg() as u64,
        panel: allocation.verification as u64, bft: allocation.bft as u64, bft_authority, bft_paid: immediate && service.is_some(),
        deadline: slot.quote.deadline, market_terminal: None, unallocated_cash: 0, gross_atoms: 0, lp_atoms: 0, miner_atoms: 0 };
    if award.review.is_some() {
        receipt.check_minimal_window(&slot.quote, daa).map_err(bad)?;
    }
    builder.bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, journal| {
        budget.consume_exec_slot_reward(&reference.reservation, issued, journal)
    })?.ok_or(bad("missing MOE3 budget journal"))?.map_err(|_| bad("MOE3 slot debit refused"))?;
    let bft_service_planned = service.is_some();
    let mut queued_service = 0u64;
    let mut locked_service = Vec::new();
    if let Some(q)=&award.review {
        if !immediate || !source_bound || !award.expiry_burn || !award.panel.is_empty() { return Err(bad("minimal reward cannot issue provisional custody or legacy service money")); }
        minimal_review::bind(builder,reference.claim,&receipt,q,award.minimal_proof.as_ref().ok_or(bad("minimal source proof missing"))?)?;
        if q.reimbursement_sompi>0 {
            builder.add_panel_payout(q.payer,q.reimbursement_sompi)?;
            queued_service=q.reimbursement_sompi;
        }
    }
    for (bond, amount) in award.panel {
        let payload = builder.state.bond(&bond).ok_or(bad("MOE3 Panel payee missing"))?.payout_payload;
        if parent.bond(&bond).map(|row| row.payout_payload) != Some(payload) { return Err(bad("MOE3 Panel destination changed")); }
        queued_service = queued_service.checked_add(amount).ok_or(bad("MOE3 Panel payout sum overflow"))?;
        if immediate { builder.add_panel_payout(payload, amount)?; } else { locked_service.push((payload, amount)); }
    }
    if let Some((_, plan)) = service {
        for (payee, amount) in plan.payments(receipt.bft) {
            queued_service = queued_service.checked_add(amount).ok_or(bad("MOE3 BFT payout sum overflow"))?;
            if immediate { builder.add_panel_payout(payee, amount)?; } else { locked_service.push((payee, amount)); }
        }
    }
    if let Some(trade) = quote {
        install_market(builder, reference.claim, point.block, &mut receipt, trade)?;
    } else {
        // A retry owns the same recipient as an immediate fill. Check the
        // accepted contract now, before deferring the market leg.
        if award.review.is_some() {
            position_fill::destination(builder.state.kernel_route.as_ref().ok_or(bad("missing award ledger"))?, reference.claim, &receipt)
                .map_err(bad)?;
        }
        let (digest, bytes) = reservation.checkpoint();
        let pending = PendingMarket { claim: reference.claim, source_root: reservation.source_point().1,
            reservation_digest: digest, reservation_bytes: bytes, offer: slot.quote, anchor: award.anchor_market };
        if let Some(terms) = deferred {
            let output_remainder = award.output_value.checked_sub(c).ok_or(bad("deferred award output shortfall"))?;
            let locked = LockedAward { subject: subject_id, policy: terms.policy_digest, award_daa: daa,
                award_blue: point.blue_score, output_remainder, bft_service_planned, market: pending, service: locked_service };
            builder.write_kernel_row_encoded_v1(TABLE, &row(b'L', reference.claim.as_byte_slice()), Some(&locked))?;
        } else if award.expiry_burn {
            market_expiry::enqueue(builder, &pending, daa)?;
        } else {
            builder.write_kernel_row_encoded_v1(TABLE, RETRY, Some(&pending))?;
        }
    }
    // A Minimal reimbursement replaces only the nominal Panel leg.
    // Unassigned BFT cash stays at source, even for deferred settlement.
    receipt.check_issued_legs(issued, queued_service, bft_service_planned).map_err(bad)?;
    super::moe3_order::batch::mdc::issue(builder, reference.claim, &receipt, issued, c)?;
    if !immediate || award.review.is_some() && builder.state.qf1_deferred_award_window(reference.claim).is_some() {
        super::qf1_terminal_court::consume_deferred_award_window(builder, reference.claim, reference.reservation, daa)?;
    }
    if qualified || source_bound {
        if builder.state.moe3_consumed_slot(reference.reservation)?.is_some() {
            return Err(bad("MOE3 EXEC reservation already consumed"));
        }
        builder.write_kernel_row_encoded_v1(TABLE, &row(b'G', reference.reservation.as_byte_slice()), Some(&(reference.claim, horizon)))?;
    }
    if source_bound {
        // An output may contain fees as well as subsidy. Only the separately
        // authenticated coinbase leg belongs to the award.
        let key = row(b'U', reference.claim.as_byte_slice());
        let owner_key = funding_owner_key(award.funding);
        if builder.state.kernel_route.as_ref().is_some_and(|r|
            r.aux.contains_key(&(TABLE, owner_key.clone())) || r.aux.contains_key(&(TABLE, key.clone()))) {
            return Err(bad("MOE3 issued output already reserved"));
        }
        builder.write_kernel_row_encoded_v1(TABLE, &owner_key, Some(&reference.claim))?;
        if let Some(policy) = policy {
            builder.write_kernel_row_encoded_v1(TABLE, &super::bmr1::qf1::award_service_key(reference.claim.as_byte_slice()), Some(&(policy.id(), period)))?;
        }
        let funding = IssuedFunding { outpoint: award.funding, output_value: award.output_value, attempt: reference.attempt, source_daa, expiry_close_slot: award.expiry_burn.then_some((reference.close, reference.slot)) };
        if immediate && award.expiry_burn {
            let debit = market_expiry::ServiceDebit::from_native_award(builder.state.kernel_route.as_ref().ok_or(bad("missing native issuance sidecar"))?,reference.claim, &receipt, &funding).map_err(bad)?;
            if debit.service_sompi != queued_service { return Err(bad("service payouts differ from source debit")); }
            if receipt.gross_atoms > 0 {
                market_expiry::ReserveDebit::from_award(debit, &receipt).map_err(bad)?;
                builder.write_kernel_row_encoded_v1(TABLE, market_expiry::AWARD_RESERVE, Some(&reference.claim))?;
            }
            if queued_service > 0 {
                builder.write_kernel_row_encoded_v1(TABLE, market_expiry::SERVICE, Some(&reference.claim))?;
            }
        }
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&funding))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &claim, Some(&receipt))?;
    for k in uses.into_iter().flatten() { builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&reference.claim))?; }
    let retained_gc2 = super::gc2_original_receipt::retain_attempt_consumption(builder, reference, work)?;
    if retained_gc2 != gc2_attempt.is_some() { return Err(bad("award source changed while recording attempt consumption")); }
    // A mature paid work has exactly one source row, regardless of how its
    // market leg settles. Market retries never run the mint again.
    if immediate && builder.extras.testnet_winner_contracts
        && parent.execution_close_role_assignment(reference.close)
            .map_err(|_|bad("invalid mature award EXEC ownership"))?.is_some()
        && builder.state.model_mining_authorized_at_cut(model, daa, builder.extras.current_protocol_cut)
        && (award.review.is_none()||builder.state.bond(&receipt.miner).is_some_and(|b|b.status==PalwBondStatusV2::Active))
        && let Some(policy) = builder.extras.exec_schedule_policy
        && policy.credit_lifetime_daa != 0 && daa >= policy.activation_daa
    {
        let route=builder.state.kernel_route.as_ref().ok_or(bad("missing mature award credit owner"))?;
        if award.review.is_some()
            && minimal_review::credit_maturity(route,reference.claim,&receipt).map_err(bad)?!=Some(daa) {
            return Err(bad("minimal EXEC credit must share actual first monetary maturity"))
        }
        let key=row(b'e',work.as_byte_slice());
        if route.aux.contains_key(&(TABLE,key.clone())){return Err(bad("EXEC credit was already issued for this Work"))}
        let expiry = daa.checked_add(policy.credit_lifetime_daa).ok_or(bad("EXEC credit expiry overflow"))?;
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&expiry))?;
        if award.review.is_some() {
            super::exec_carrier::tx_budget::issue(builder, super::exec_carrier::tx_budget::Boundary::Maturity(reference.claim), daa)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod funding_tests {
    use super::*;

    #[test]
    fn autonomous_missing_service_preserves_unassigned_leg_and_legacy_guard() {
        let owner = Hash64::from_u64_word(8);
        assert!(service_owner(false, None, None).is_err());
        assert_eq!(service_owner(true, None, None).unwrap(), Hash64::default());
        for autonomous in [false, true] {
            assert!(service_owner(autonomous, None, Some(Hash64::default())).is_err());
            assert!(service_owner(autonomous, None, Some(owner)).is_err());
            assert!(service_owner(autonomous, Some(owner), Some(Hash64::default())).is_err());
            assert_eq!(service_owner(autonomous, Some(owner), None).unwrap(), owner);
            assert_eq!(service_owner(autonomous, Some(owner), Some(owner)).unwrap(), owner);
        }
    }

    #[test]
    fn deferred_economic_readiness_requires_positive_depth_and_all_conditions() {
        let complete = DeferredEconomicReadiness { court_ready: true, frontier_covers_award: true, later_anchors: 30, required: 30 };
        assert!(complete.ready());
        for pending in [
            DeferredEconomicReadiness { later_anchors: 29, ..complete }, DeferredEconomicReadiness { required: 0, ..complete },
            DeferredEconomicReadiness { frontier_covers_award: false, ..complete }, DeferredEconomicReadiness { court_ready: false, ..complete },
        ] { assert!(!pending.ready()); }
    }

    #[test]
    fn deferred_frontier_requires_the_selected_award_and_state_branch() {
        let h = Hash64::from_u64_word;
        let history = |lo, hi| [(h(1), h(1)), (h(1), h(2)), (h(1), h(3)), (h(2), h(3))].contains(&(lo, hi));
        assert!(frontier_covers_award(h(1), 100, (101, h(2)), h(3), history));
        assert!(frontier_covers_award(h(1), 100, (100, h(1)), h(3), history));
        assert!(!frontier_covers_award(h(1), 100, (99, h(1)), h(3), history));
        assert!(!frontier_covers_award(h(1), 100, (100, h(2)), h(3), history));
        assert!(!frontier_covers_award(h(1), 100, (101, h(4)), h(3), history));
        assert!(!frontier_covers_award(h(1), 100, (101, h(2)), h(4), history));
        assert!(!frontier_covers_award(h(1), 100, (101, h(2)), h(3), |_, _| false));
    }

    #[test]
    fn public_source_requires_the_candidate_admission_profile() {
        use crate::config::params::{ForkActivation, Params};
        use crate::network::{NetworkId, NetworkType};
        let mut testnet = Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12));
        testnet.palw_common_admission_v1 = Some(ForkActivation::new(101));
        assert!(!public_source_active(&testnet, 100));
        assert!(public_source_active(&testnet, 101));
        testnet.palw_common_admission_v1 = None;
        assert!(!public_source_active(&testnet, u64::MAX));

        let mut mainnet = Params::from(NetworkId::new(NetworkType::Mainnet));
        mainnet.palw_common_admission_v1 = Some(ForkActivation::new(101));
        assert!(!public_source_active(&mainnet, 101));
    }

    #[test]
    fn deferred_custody_script_and_request_bind_the_network_and_original_slot() {
        let h = Hash64::from_u64_word;
        let genesis = h(11);
        let job = Moe2AwardReference { claim: h(2), attempt: [3; 32], close: h(4), slot: 5, reservation: h(6) };
        let request = deferred_source_template_request(genesis, job);
        assert_eq!(SourceContract::from_request(&request), Some(SourceContract::Deferred));
        assert_eq!(source_template_reference(genesis, &request), Ok(job));
        let locked = SourceContract::Deferred.script(genesis, job);
        assert!(is_deferred_source_script(&locked));
        assert_eq!(locked.script().last(), Some(&0));
        assert!(!is_deferred_source_script(&funding_script(genesis, job)));
        assert_ne!(locked, deferred_source_script(h(12), job));
        assert_ne!(locked, deferred_source_script(genesis, Moe2AwardReference { slot: 6, ..job }));
    }

    #[test]
    fn ordinary_pq_template_destination_is_bound_to_one_network_and_job() {
        let h = Hash64::from_u64_word;
        let genesis = h(11);
        let job = Moe2AwardReference { claim: h(2), attempt: [3; 32], close: h(4), slot: 5, reservation: h(6) };
        let request = source_template_request(genesis, job);
        assert!(std::str::from_utf8(&request).is_ok());
        let script = funding_script(genesis, source_template_reference(genesis, &request).unwrap());
        assert_eq!(script, funding_script(genesis, job));
        assert!(crate::mldsa87_primitives::p2pkh_mldsa87_payload(&script).is_some());
        assert_ne!(script, funding_script(genesis, Moe2AwardReference { slot: 6, ..job }));
        assert_ne!(script, funding_script(h(12), job));
        assert!(source_template_reference(h(12), &request).is_err());
        assert!(source_template_reference(genesis, &request[..request.len() - 1]).is_err());
        let mut corrupt = request;
        *corrupt.last_mut().unwrap() = b'!';
        assert!(source_template_reference(genesis, &corrupt).is_err());
    }
}

#[cfg(test)]
mod conservation_tests {
    use super::*;

    #[test]
    fn filled_receipt_rejects_shifted_atoms_with_the_same_total() {
        let id = Hash64::from_u64_word(1);
        let mut receipt = AwardReceipt {
            source: id, block: id, work: id, model: id, reservation: id,
            miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id, 0)),
            coinbase: 101, purchase: 71, lp_cash: 20, panel: 5, bft: 5,
            bft_authority: id, bft_paid: true, deadline: 100, market_terminal: Some(id),
            unallocated_cash: 0, gross_atoms: 702, lp_atoms: 197, miner_atoms: 505,
        };
        receipt.check_conservation().unwrap();
        receipt.lp_atoms += 1;
        receipt.miner_atoms -= 1;
        assert!(receipt.check_conservation().is_err());
    }

    #[test]
    fn restored_legacy_cash_and_service_rights_follow_the_source_period() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        use crate::palw_tb1::mad2_admission::service::{PERIOD_DAA, Plan};

        let id = Hash64::from_u64_word;
        let claim = id(1);
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default());
        let funding = IssuedFunding {
            outpoint: crate::tx::TransactionOutpoint::new(id(4), 1), output_value: 103,
            attempt: [4; 32], source_daa: 2 * PERIOD_DAA - 1, expiry_close_slot: None,
        };
        let mut receipt = AwardReceipt {
            source: id(5), block: id(6), work: id(7), model: id(8), reservation: id(9),
            miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(10), 0)),
            coinbase: 100, purchase: 70, lp_cash: 20, panel: 5, bft: 5,
            bft_authority: id(11), bft_paid: false, deadline: 2 * PERIOD_DAA + 2,
            market_terminal: Some(id(12)), unallocated_cash: 90, gross_atoms: 0, lp_atoms: 0, miner_atoms: 0,
        };
        let receipt_key = (TABLE, row(b'r', claim.as_byte_slice()));
        route.aux.insert(receipt_key.clone(), borsh::to_vec(&receipt).unwrap());
        for key in [row(b's', receipt.source.as_byte_slice()), row(b'w', receipt.work.as_byte_slice()),
                    row(b'a', &funding.attempt), funding_owner_key(funding.outpoint)] {
            route.aux.insert((TABLE, key), borsh::to_vec(&claim).unwrap());
        }
        route.aux.insert((TABLE, row(b'U', claim.as_byte_slice())), borsh::to_vec(&funding).unwrap());
        route.aux.insert((TABLE, row(b'G', receipt.reservation.as_byte_slice())), borsh::to_vec(&(claim, receipt.deadline)).unwrap());
        let plan = |period| Plan { parent: id(13), period, payees: vec![id(14)] };
        let plan_key = |period: u64| (TABLE, row(b'f', &period.to_be_bytes()));
        route.aux.insert(plan_key(2), borsh::to_vec(&(receipt.bft_authority, plan(2))).unwrap());
        route.check_moe3_snapshot(None).unwrap();
        let extra_attempt = (TABLE, row(b'a', &[19; 32]));
        route.aux.insert(extra_attempt.clone(), borsh::to_vec(&claim).unwrap());
        assert!(route.check_moe3_snapshot(None).is_err());
        route.aux.insert(extra_attempt.clone(), borsh::to_vec(&id(20)).unwrap());
        assert!(route.check_moe3_snapshot(None).is_err());
        route.aux.remove(&extra_attempt);
        receipt.bft_paid = true;
        route.aux.insert(receipt_key, borsh::to_vec(&receipt).unwrap());
        assert!(route.check_moe3_snapshot(None).is_err());
        route.aux.insert(plan_key(1), borsh::to_vec(&(id(15), plan(1))).unwrap());
        assert!(route.check_moe3_snapshot(None).is_err());
        route.aux.insert(plan_key(1), borsh::to_vec(&(receipt.bft_authority, plan(1))).unwrap());
        route.check_moe3_snapshot(None).unwrap();
    }
}
