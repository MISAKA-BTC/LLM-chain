//! RFC-0016 award tied to a signed EXEC slot and its own selected-parent
//! subsidy. Entries share the normal native kernel journal and rollback delta.
use super::*;
use super::qf1_terminal_court::{TABLE, key};
use crate::palw_model_market_v1::{
    moe2::{award_reference::Moe2AwardReference, settlement::{Moe2ExecSlot, Moe2WorkerRelease}},
    moe3::{MarketAmounts, purchased_position_split, reservation::ReservationBook},
};
use crate::palw_security_certification_v1::Fow1CertificationSubjectV1;
use crate::palw_tb1::qf1_work_carrier::CertifiedQf1Work;
use crate::tx::ScriptPublicKey;

#[cfg(test)]
mod debit_tests;
mod winner_permit;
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
        if self.coinbase == 0 || self.panel != self.coinbase / 20 || self.bft != self.coinbase / 20
            || self.lp_cash != self.coinbase / 5 || market.checked_add(self.panel).and_then(|n| n.checked_add(self.bft)) != Some(self.coinbase)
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
            || receipt.coinbase.checked_add(self.output_remainder) != Some(funding.output_value)
            || service.is_none() || service != expected_service
        {
            return Err("deferred MOE3 custody differs from the accepted award");
        }
        self.market.checked_source(receipt)?;
        Ok(())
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
        let uses = [row(b's', receipt.source.as_byte_slice()), row(b'w', receipt.work.as_byte_slice()), row(b'a', attempt)];
        uses.iter().all(|k| route.aux_row::<Hash64>(TABLE, k) == Some(claim)).then_some(receipt)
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
        let subject = self.qf1_final_attempt_owner(&job.attempt).ok_or((NotFound, "missing MOE3 Final for attempt"))?;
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
        self.qf1_deferred_award_ready(job.claim, subject, daa).map_err(|reason| (WouldBlock, reason))?;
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
                let locked: Option<LockedAward> = route.aux_row(TABLE, &row(b'L', claim.as_byte_slice()));
                if let Some(locked) = &locked {
                    locked.check(route, claim, &receipt, &funding).map_err(invalid)?;
                    if included.is_some_and(|daa| daa != locked.award_daa) {
                        return Err(invalid("MOE3 custody DAA differs from its award header"));
                    }
                }
                if locked.is_none() && funding.expiry_close_slot.is_some() && self.last_point().is_some_and(|p| p.block == receipt.block) {
                    let debit = market_expiry::ServiceDebit::from_award(claim, &receipt, &funding).map_err(invalid)?;
                    if (debit.service_sompi > 0) != (pending_service == Some(claim)) {
                        return Err(invalid("missing or unexpected service debit at award tip"));
                    }
                }
                if funding.expiry_close_slot.is_some() && let Some(terminal) = receipt.market_terminal {
                    let terminal_daa = if terminal == receipt.block { included } else { header_daa(terminal)? };
                    if let Some(daa) = terminal_daa {
                        receipt.check_market_terminal_daa(daa).map_err(invalid)?;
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
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice()))) else { return Ok(None) };
        let locked: LockedAward = borsh::from_slice(raw).map_err(|_| "invalid deferred award custody")?;
        let receipt = self.moe3_award_receipt(claim).ok_or("missing deferred award receipt")?;
        let funding = self.moe3_issued_funding(claim).ok_or("missing deferred award outpoint")?;
        let terms = super::qf1_terminal_court::deferred_award_contract(route, claim).ok_or("missing deferred award policy")?;
        locked.check(route, claim, &receipt, &funding)?;
        let daa = self.last_point().ok_or("missing deferred award selected point")?.daa_score;
        let (frontier_blue, frontier_block) = self.safe_frontier();
        let covers_award = frontier_block != Hash64::default() && frontier_blue >= locked.award_blue;
        let court_ready = self.qf1_g14_anchor_economically_valid(claim, daa);
        let count = self.qf1_economic_anchor_depth(locked.award_blue, daa, terms.economic_depth)?;
        Ok(Some(serde_json::json!({
            "custody": "locked",
            "awardDaa": locked.award_daa,
            "awardBlue": locked.award_blue,
            "fundedRewardSompi": receipt.coinbase,
            "outputRemainderSompi": locked.output_remainder,
            "courtReady": court_ready,
            "safeFrontierCoversAward": covers_award,
            "eligibleLaterAnchorsUpToRequired": count,
            "requiredLaterAnchors": terms.economic_depth,
            "economicConditionsMet": court_ready && covers_award && count >= terms.economic_depth,
            "spendable": false,
        })))
    }

    pub fn moe3_award_receipt(&self, claim: Hash64) -> Option<AwardReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(b'r', claim.as_byte_slice()))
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

    pub fn moe3_attempt_consumed(&self, attempt: &[u8; 32]) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(b'a', attempt))))
    }
}

impl crate::palw_kernel_route_v1::PalwKernelRouteStateV1 {
    pub(super) fn issued_exec_credit(&self, work: Hash64) -> Option<(AwardReceipt, Hash64, u64)> {
        let expiry: u64 = self.aux_row(TABLE, &row(b'e', work.as_byte_slice()))?;
        let claim: Hash64 = self.aux_row(TABLE, &row(b'w', work.as_byte_slice()))?;
        let award: AwardReceipt = self.aux_row(TABLE, &row(b'r', claim.as_byte_slice()))?;
        let source_claim: Hash64 = self.aux_row(TABLE, &row(b's', award.source.as_byte_slice()))?;
        if expiry == 0 || award.work != work || source_claim != claim {
            return None;
        }
        award.check_conservation().ok()?;
        Some((award, claim, expiry))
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

fn install_market(
    builder: &mut TransitionBuilder<'_>, block: Hash64, receipt: &mut AwardReceipt, quote: crate::palw_model_market_v1::moe3::MarketQuote,
) -> Result<(), PalwStateV2Error> {
    let account = position(receipt.model, receipt.miner);
    let held: u128 = builder.state.position_value(&account)?;
    let atoms = held.checked_add(quote.miner_atoms)
        .ok_or(PalwStateV2Error::Overflow("MOE3 position atoms"))?;
    receipt.market_terminal = Some(block);
    receipt.gross_atoms = quote.gross_atoms;
    receipt.lp_atoms = quote.lp_atoms;
    receipt.miner_atoms = quote.miner_atoms;
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &receipt.model.as_bytes()), Some(&quote.after))?;
    builder.write_kernel_row_encoded_v1(TABLE, &account, Some(&atoms))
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
        install_market(builder, point.block, &mut receipt, trade)?;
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
}

impl Award {
    /// The block owner checks the exact worker subsidy destination, ordinary
    /// coinbase outputs and quote anchor header. Work includes the winning
    /// ticket, public Readout and authenticated PANEL directions.
    pub fn from_work(
        parent: &PalwChainStateV2, anchor: &PalwChainStateV2, slot: Moe2ExecSlot,
        source_sompi: u64, funding: crate::tx::TransactionOutpoint, output_value: u64, expiry_burn: bool, work: &CertifiedQf1Work<'_>, protocol_cut: Option<u64>,
    ) -> Result<Self, &'static str> {
        let subject = work.certification_subject();
        let source = parent.last_point().ok_or("MOE3 source absent")?;
        if slot.quote.plan != crate::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms
            || subject.class != slot.quote.model || subject.work != work.key()
            || work.registered_readout().0 != source.block
            || anchor.last_point().is_none_or(|p| p.block != slot.quote.quote_anchor
                || !anchor.model_mining_authorized_at_cut(subject.class, p.daa_score, protocol_cut))
            || !parent.paid_work_authorized(&subject, source.daa_score, protocol_cut)
            || source_sompi == 0 || source_sompi > output_value || source_sompi > source.subsidy || source_sompi > slot.quote.limits.max_reward
        {
            return Err("MOE3 award differs from its signed source or quote");
        }
        subject.source.check_execution_slot(subject.source.claim, subject.source.attempt, &slot)?;
        let panel_total = source_sompi / 20;
        let panel = if panel_total == 0 { Vec::new() } else {
            let seats = work.panel_reward_bonds(parent)?;
            if seats.is_empty() { return Err("missing MOE3 approved Panel seats"); }
            crate::palw_model_market_v1::moe3::service_payments(&seats, panel_total).collect()
        };
        Ok(Self { source: source.block, subject, slot, source_sompi, funding, output_value, expiry_burn, panel,
            anchor_market: anchor.moe3_market(subject.class).ok_or("missing MOE3 price anchor")? })
    }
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
    let daa = point.daa_score;
    let slot = award.slot;
    if !builder.extras.private_common_admission || parent.last_point().map(|p| p.block) != Some(award.source)
        || !builder.state.paid_work_authorized(&subject, daa, builder.extras.current_protocol_cut)
        || !builder.state.qf1_award_court_ready(reference.claim, daa)
        || builder.state.private_moe2_exec_settlement(&reference.claim).is_some()
        || builder.state.private_moe2_attempt_work(&reference.attempt).is_some()
        || builder.state.private_moe2_work_claim(&work).is_some()
    { return Err(bad("MOE3 award is unavailable on the selected branch")); }
    let route = builder.state.kernel_route.as_ref().ok_or(bad("missing MOE3 ledger"))?;
    let claim = row(b'r', reference.claim.as_byte_slice());
    let uses = [row(b's', award.source.as_byte_slice()), row(b'w', work.as_byte_slice()), row(b'a', &reference.attempt)];
    if std::iter::once(&claim).chain(uses.iter()).any(|k| route.aux.contains_key(&(TABLE, k.clone()))) {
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
    if qualified && !builder.state.winner_court_owned_by(slot.quote.deadline, reference.reservation, reference.claim).map_err(bad)? {
        return Err(bad("winner award requires ownership of its original signed slot"));
    }
    let subject_id = Hash64::from_bytes(*subject.id());
    let deferred = parent.qf1_deferred_award_ready(reference.claim, subject_id, daa).map_err(bad)?;
    if builder.state.qf1_deferred_award_ready(reference.claim, subject_id, daa).map_err(bad)? != deferred {
        return Err(bad("deferred award eligibility changed since the selected parent"));
    }
    let payment = subject.certified_payment(parent, builder.params, daa).ok_or(bad("missing MOE3 Final or Gate C"))?;
    if subject.certified_payment(&builder.state, builder.params, daa) != Some(payment) {
        return Err(bad("MOE3 certified payment changed"));
    }
    let horizon = payment.minimum_liability_until();
    let immediate = deferred.is_none();
    let vest_until = if immediate { None } else {
        Some(horizon.checked_add(1).ok_or(bad("deferred award liability horizon overflow"))?)
    };
    let release = Moe2WorkerRelease { reward: c, miner_now: 0, panel_now: if immediate { c/20 } else { 0 }, vest_until,
        liability_until: horizon, signed_hard_deadline: slot.quote.deadline, material_ttl_until: horizon,
        retire_not_before: horizon };
    payment.check_release(daa, &release, immediate).map_err(bad)?;
    if immediate {
        for s in [parent, &builder.state] {
            payment.check_anchor_maturity(s, daa, builder.params.window_court(), super::palw_settled_anchor_depth_v1(builder.extras)).map_err(bad)?;
        }
    }
    let (bond_collateral, other_live_liability, bond_locked_until) = builder.state.bond_liability_terms_v1(&funds.bond, funds.liability_sompi);
    let policy = &builder.params.bond_budget().ok_or(bad("MOE3 budget absent"))?.policy;
    palw_settlement_liability_sourced_v1(&PalwSettlementTermsSourcedV1 {
        reserved_reward: Ok(funds.reserved.reward_sompi), consumed_reward: Ok(funds.consumed.reward_sompi),
        draw: c, payment: c, paid_now: if immediate { c } else { 0 }, exported_before: Ok(funds.consumed.reward_sompi),
        export_cap: Ok(crate::palw_bond_budget_v1::palw_bond_budget_export_cap_v1(policy, funds.liability_sompi)),
        liability_sompi: Ok(funds.liability_sompi), bond_collateral, other_live_liability, bond_locked_until,
        liability_until: Ok(horizon), signed_hard_deadline: Ok(slot.quote.deadline), material_ttl_until: Ok(horizon),
        vest_until, retire_not_before: Ok(horizon), now: daa,
    }).map_err(|_| bad("MOE3 liability insufficient"))?;
    let mut book = ReservationBook::default();
    book.reserve(parent, c.into(), &[(model, 1)], None).map_err(|_| bad("MOE3 source reservation refused"))?;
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
    let authority = authority_state.mad2_admission_authority().ok_or(bad("MOE3 BFT service owner absent"))?;
    let source_daa = parent.last_point().ok_or(bad("MOE3 service source missing"))?.daa_score;
    let policy = builder.extras.bmr1_policy.filter(|p| source_daa >= p.from_daa);
    let period = match policy {
        Some(p) => p.period(source_daa).ok_or(bad("invalid BMR1 service period"))?,
        None => source_daa / crate::palw_tb1::mad2_admission::service::PERIOD_DAA,
    };
    let service = parent.read_bmr1_service_plan(policy, period)?;
    if service.as_ref().is_some_and(|(owner, _)| *owner != authority.block) {
        return Err(bad("MOE3 service plan differs from source authority"));
    }
    let mut receipt = AwardReceipt { source: award.source, block: point.block, work, model, reservation: reference.reservation,
        miner: payment.miner, coinbase: c, purchase: budget.purchase() as u64, lp_cash: budget.lp_leg() as u64,
        panel: allocation.verification as u64, bft: allocation.bft as u64, bft_authority: authority.block, bft_paid: immediate && service.is_some(),
        deadline: slot.quote.deadline, market_terminal: None, unallocated_cash: 0, gross_atoms: 0, lp_atoms: 0, miner_atoms: 0 };
    builder.bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, journal| {
        budget.consume_exec_slot_reward(&reference.reservation, c, journal)
    })?.ok_or(bad("missing MOE3 budget journal"))?.map_err(|_| bad("MOE3 slot debit refused"))?;
    let bft_service_planned = service.is_some();
    let mut queued_service = 0u64;
    let mut locked_service = Vec::new();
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
        install_market(builder, point.block, &mut receipt, trade)?;
    } else {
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
    receipt.check_conservation().map_err(bad)?;
    if !immediate {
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
            let debit = market_expiry::ServiceDebit::from_award(reference.claim, &receipt, &funding).map_err(bad)?;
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
    for k in uses { builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&reference.claim))?; }
    // A mature paid work has exactly one source row, regardless of how its
    // market leg settles. Market retries never run the mint again.
    if immediate && builder.extras.testnet_winner_contracts && parent.tb1_winner_close_assignment(reference.close).is_some()
        && builder.state.model_mining_authorized_at_cut(model, daa, builder.extras.current_protocol_cut)
        && let Some(policy) = builder.extras.exec_schedule_policy
        && policy.credit_lifetime_daa != 0 && daa >= policy.activation_daa
    {
        let expiry = daa.checked_add(policy.credit_lifetime_daa).ok_or(bad("EXEC credit expiry overflow"))?;
        builder.write_kernel_row_encoded_v1(TABLE, &row(b'e', work.as_byte_slice()), Some(&expiry))?;
    }
    Ok(())
}

#[cfg(test)]
mod funding_tests {
    use super::*;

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
