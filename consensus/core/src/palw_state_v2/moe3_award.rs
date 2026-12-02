//! Private RFC-0016 award tied to a signed EXEC slot and its own selected-parent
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

mod winner_permit;
pub(crate) use winner_permit::validate_winner_permits;

pub const TAG: &[u8; 8] = b"MOE3PAY1";

/// A P2PKH destination derived directly from the salted genesis and the full
/// job reference. Spending it would require an ML-DSA verification key whose
/// address hash is this prescribed digest. No such key is generated.
pub fn funding_script(genesis: Hash64, reference: Moe2AwardReference) -> ScriptPublicKey {
    use sha3::{Digest, Sha3_512};
    let payload = Sha3_512::new().chain_update(b"MISAKA/private/MOE3/PQ-source/v1")
        .chain_update(genesis.as_bytes()).chain_update(reference.encode()).finalize().into();
    crate::mldsa87_primitives::p2pkh_mldsa87_spk(&payload)
}

/// RPC-only template request. The block commits the derived P2PKH script;
/// these request bytes do not consume the coinbase extra-data budget.
pub const SOURCE_REQUEST: &[u8; 8] = b"MOE3SRC1";

pub fn source_template_request(genesis: Hash64, reference: Moe2AwardReference) -> Vec<u8> {
    // gRPC represents extra_data as a UTF-8 string, whereas wRPC uses bytes.
    let wire = [genesis.as_byte_slice().as_slice(), reference.encode().as_slice()].concat();
    [SOURCE_REQUEST.as_slice(), faster_hex::hex_string(&wire).as_bytes()].concat()
}

pub fn source_template_reference(genesis: Hash64, request: &[u8]) -> Result<Moe2AwardReference, &'static str> {
    let hex = request.strip_prefix(SOURCE_REQUEST).ok_or("missing MOE3 source request tag")?;
    let mut wire = [0; 64 + Moe2AwardReference::ENCODED_LEN];
    if hex.len() != 2 * wire.len() || faster_hex::hex_decode(hex, &mut wire).is_err() {
        return Err("invalid MOE3 source request encoding");
    }
    let encoded = wire.strip_prefix(genesis.as_byte_slice()).ok_or("MOE3 source request differs from the drill genesis")?;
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
    /// None while the one permitted market retry is pending.
    pub market_terminal: Option<Hash64>,
    /// Amount permanently left in the source’s designated P2PKH sink.
    pub unallocated_cash: u64,
    pub gross_atoms: u128,
    pub lp_atoms: u128,
    pub miner_atoms: u128,
}

impl AwardReceipt {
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

pub(super) fn row(kind: u8, id: &[u8]) -> Vec<u8> {
    let mut bytes = b"MOE3".to_vec();
    bytes.push(kind);
    bytes.extend_from_slice(id);
    bytes
}

pub(super) fn position(model: Hash64, miner: PalwBondKeyV2) -> Vec<u8> {
    let mut key = row(b'p', model.as_byte_slice());
    key.extend_from_slice(miner.0.transaction_id.as_byte_slice());
    key.extend_from_slice(&miner.0.index.to_be_bytes());
    key
}

impl PalwChainStateV2 {
    /// Observe a completed market leg and the three one-use records in one pinned state.
    pub fn moe3_terminal_award(&self, claim: Hash64, attempt: &[u8; 32]) -> Option<AwardReceipt> {
        let route = self.kernel_route.as_ref()?;
        let receipt: AwardReceipt = route.aux_row(TABLE, &row(b'r', claim.as_byte_slice()))?;
        receipt.market_terminal?;
        let uses = [row(b's', receipt.source.as_byte_slice()), row(b'w', receipt.work.as_byte_slice()), row(b'a', attempt)];
        uses.iter().all(|k| route.aux_row::<Hash64>(TABLE, k) == Some(claim)).then_some(receipt)
    }

    /// Resolve a template commitment against an unspent slot and its accepted
    /// Final. Candidate acceptance still reprices and checks the complete work.
    pub fn moe3_template_original(&self, job: Moe2AwardReference, daa: u64, protocol_cut: Option<u64>) -> Result<Hash64, &'static str> {
        job.check_parent_unspent(self)?;
        let row = job.parent_reservation(self, daa)?;
        let model = row.model.ok_or("missing MOE3 reservation model")?.0;
        let subject = self.qf1_final_attempt_owner(&job.attempt).ok_or("missing MOE3 Final for attempt")?;
        let receipt = self.fow1_public_final_receipt(&subject.as_bytes()).ok_or("missing MOE3 Final receipt")?;
        if receipt.claim != job.claim || !self.model_mining_authorized_at_cut(model, daa, protocol_cut) || self.moe3_market(model).is_none()
            || self.qf1_terminal_blocks_award(job.claim) || self.qf1_court_outcome_at(job.claim, daa) != Some(Qf1CourtOutcome::ReplayVerified)
        {
            return Err("MOE3 funding request has no available Final for its reservation");
        }
        self.fow1_public_original(job.claim).ok_or("missing MOE3 registered Original")
    }

    pub fn moe3_service_plan(&self, period: u64) -> Option<(Hash64, crate::palw_tb1::mad2_admission::service::Plan)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(b'f', &period.to_be_bytes()))
    }

    pub fn moe3_award_receipt(&self, claim: Hash64) -> Option<AwardReceipt> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &row(b'r', claim.as_byte_slice()))
    }

    pub fn moe3_position_atoms(&self, model: Hash64, miner: PalwBondKeyV2) -> u128 {
        self.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, &position(model, miner))).unwrap_or_default()
    }

    pub fn moe3_work_consumed(&self, work: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(b'w', work.as_byte_slice()))))
    }

    pub fn moe3_attempt_consumed(&self, attempt: &[u8; 32]) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, row(b'a', attempt))))
    }
}

pub(super) const RETRY: &[u8] = b"MOE3/retry/v1";

#[derive(Clone, Debug, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(super) struct PendingMarket {
    claim: Hash64,
    source_root: Hash64,
    reservation_digest: Hash64,
    reservation_bytes: Vec<u8>,
    offer: crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote,
    anchor: MarketAmounts,
}

fn market_quote(
    reservation: &crate::palw_model_market_v1::moe3::reservation::SourceReservation,
    offer: &crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote,
    anchor: &MarketAmounts, live: &MarketAmounts,
) -> Result<Option<crate::palw_model_market_v1::moe3::MarketQuote>, PalwStateV2Error> {
    use crate::palw_model_market_v1::moe3::{Refusal, reservation::ReservationError};
    match reservation.quote_signed(offer, anchor, live) {
        Ok(quote) => Ok(Some(quote)),
        Err(ReservationError::Accounting(Refusal::OutsideQuote | Refusal::LiquidityDust)) => Ok(None),
        Err(_) => Err(PalwStateV2Error::DeltaMismatch("invalid MOE3 reserve or quote")),
    }
}

fn install_market(
    builder: &mut TransitionBuilder<'_>, block: Hash64, receipt: &mut AwardReceipt, quote: crate::palw_model_market_v1::moe3::MarketQuote,
) -> Result<(), PalwStateV2Error> {
    let atoms = builder.state.moe3_position_atoms(receipt.model, receipt.miner).checked_add(quote.miner_atoms)
        .ok_or(PalwStateV2Error::Overflow("MOE3 position atoms"))?;
    receipt.market_terminal = Some(block);
    receipt.gross_atoms = quote.gross_atoms;
    receipt.lp_atoms = quote.lp_atoms;
    receipt.miner_atoms = quote.miner_atoms;
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &receipt.model.as_bytes()), Some(&quote.after))?;
    builder.write_kernel_row_encoded_v1(TABLE, &position(receipt.model, receipt.miner), Some(&atoms))
}

/// A source funds at most one market retry, on the very next selected block.
/// Execute after governance and Court transitions so neither a stop nor an
/// opening review can be overtaken by previously reserved market spending.
pub(super) fn retry_market(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let Some(pending) = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row::<PendingMarket>(TABLE, RETRY)) else { return Ok(()) };
    let mut receipt = builder.state.moe3_award_receipt(pending.claim).ok_or(bad("MOE3 pending award absent"))?;
    if receipt.market_terminal.is_some() || receipt.model != pending.offer.model { return Err(bad("MOE3 pending award mismatch")); }
    let mut quote = None;
    if point.daa_score <= receipt.deadline && builder.state.model_mining_authorized_at_cut(receipt.model, point.daa_score, builder.extras.current_protocol_cut)
        && !builder.state.qf1_terminal_blocks_award(pending.claim)
        && builder.state.qf1_court_outcome_at(pending.claim, point.daa_score) == Some(Qf1CourtOutcome::ReplayVerified)
    {
        let mut book = ReservationBook::default();
        book.restore_source(receipt.source, pending.source_root, pending.reservation_digest, &pending.reservation_bytes)
            .map_err(|_| bad("MOE3 pending source commitment differs"))?;
        let reservation = book.get(receipt.source).ok_or(bad("MOE3 pending source absent"))?;
        let market = builder.state.moe3_market(receipt.model).ok_or(bad("MOE3 pending market absent"))?;
        quote = market_quote(reservation, &pending.offer, &pending.anchor, &market)?;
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
    panel: Vec<(PalwBondKeyV2, u64)>,
}

impl Award {
    /// The block owner checks the exact worker subsidy destination, ordinary
    /// coinbase outputs and quote anchor header. Work includes the winning
    /// ticket, public Readout and authenticated PANEL directions.
    pub fn from_work(
        parent: &PalwChainStateV2, anchor: &PalwChainStateV2, slot: Moe2ExecSlot,
        source_sompi: u64, work: &CertifiedQf1Work<'_>, protocol_cut: Option<u64>,
    ) -> Result<Self, &'static str> {
        let subject = work.certification_subject();
        let source = parent.last_point().ok_or("MOE3 source absent")?;
        if slot.quote.plan != crate::palw_model_market_v1::moe2::Moe2WorkerPlan::Moe3Atoms
            || subject.class != slot.quote.model || subject.work != work.key()
            || work.registered_readout().0 != source.block
            || anchor.last_point().is_none_or(|p| p.block != slot.quote.quote_anchor
                || !anchor.model_mining_authorized_at_cut(subject.class, p.daa_score, protocol_cut))
            || !parent.model_mining_authorized_at_cut(subject.class, source.daa_score, protocol_cut)
            || source_sompi == 0 || source_sompi > source.subsidy || source_sompi > slot.quote.limits.max_reward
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
        Ok(Self { source: source.block, subject, slot, source_sompi, panel,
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
        || !builder.state.model_mining_authorized_at_cut(model, daa, builder.extras.current_protocol_cut)
        || builder.state.qf1_court_outcome_at(reference.claim, daa) != Some(Qf1CourtOutcome::ReplayVerified)
        || builder.state.qf1_terminal_blocks_award(reference.claim)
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
    let payment = subject.certified_payment(parent, builder.params, daa).ok_or(bad("missing MOE3 Final or Gate C"))?;
    if subject.certified_payment(&builder.state, builder.params, daa) != Some(payment) {
        return Err(bad("MOE3 certified payment changed"));
    }
    let horizon = payment.minimum_liability_until();
    let release = Moe2WorkerRelease { reward: c, miner_now: 0, panel_now: c/20, vest_until: None,
        liability_until: horizon, signed_hard_deadline: slot.quote.deadline, material_ttl_until: horizon,
        retire_not_before: horizon };
    payment.check_release(daa, &release, true).map_err(bad)?;
    for s in [parent, &builder.state] {
        payment.check_anchor_maturity(s, daa, builder.params.window_court(), super::palw_settled_anchor_depth_v1(builder.extras)).map_err(bad)?;
    }
    let (bond_collateral, other_live_liability, bond_locked_until) = builder.state.bond_liability_terms_v1(&funds.bond, funds.liability_sompi);
    let policy = &builder.params.bond_budget().ok_or(bad("MOE3 budget absent"))?.policy;
    palw_settlement_liability_sourced_v1(&PalwSettlementTermsSourcedV1 {
        reserved_reward: Ok(funds.reserved.reward_sompi), consumed_reward: Ok(funds.consumed.reward_sompi),
        draw: c, payment: c, paid_now: c, exported_before: Ok(funds.consumed.reward_sompi),
        export_cap: Ok(crate::palw_bond_budget_v1::palw_bond_budget_export_cap_v1(policy, funds.liability_sompi)),
        liability_sompi: Ok(funds.liability_sompi), bond_collateral, other_live_liability, bond_locked_until,
        liability_until: Ok(horizon), signed_hard_deadline: Ok(slot.quote.deadline), material_ttl_until: Ok(horizon),
        vest_until: None, retire_not_before: Ok(horizon), now: daa,
    }).map_err(|_| bad("MOE3 liability insufficient"))?;
    let mut book = ReservationBook::default();
    book.reserve(parent, c.into(), &[(model, 1)], None).map_err(|_| bad("MOE3 source reservation refused"))?;
    let reservation = book.get(award.source).ok_or(bad("MOE3 source missing"))?;
    let market = builder.state.moe3_market(model).ok_or(bad("MOE3 market missing"))?;
    let quote = market_quote(reservation, &slot.quote, &award.anchor_market, &market)?;
    let allocation = reservation.allocation();
    let budget = allocation.models[&model];
    let authority = builder.state.mad2_admission_authority().ok_or(bad("MOE3 BFT service owner absent"))?;
    let period = parent.last_point().ok_or(bad("MOE3 service source missing"))?.daa_score / crate::palw_tb1::mad2_admission::service::PERIOD_DAA;
    let service = parent.moe3_service_plan(period);
    if service.as_ref().is_some_and(|(owner, plan)| *owner != authority.block || plan.period != period || plan.payees.is_empty()) {
        return Err(bad("MOE3 service plan differs from source authority"));
    }
    let mut receipt = AwardReceipt { source: award.source, block: point.block, work, model, reservation: reference.reservation,
        miner: payment.miner, coinbase: c, purchase: budget.purchase() as u64, lp_cash: budget.lp_leg() as u64,
        panel: allocation.verification as u64, bft: allocation.bft as u64, bft_authority: authority.block, bft_paid: service.is_some(),
        deadline: slot.quote.deadline, market_terminal: None, unallocated_cash: 0, gross_atoms: 0, lp_atoms: 0, miner_atoms: 0 };
    builder.bond_budget_op(PalwBudgetGrowthV1::point(), |budget, _, journal| {
        budget.consume_exec_slot_reward(&reference.reservation, c, journal)
    })?.ok_or(bad("missing MOE3 budget journal"))?.map_err(|_| bad("MOE3 slot debit refused"))?;
    for (bond, amount) in award.panel {
        let payload = builder.state.bond(&bond).ok_or(bad("MOE3 Panel payee missing"))?.payout_payload;
        if parent.bond(&bond).map(|row| row.payout_payload) != Some(payload) { return Err(bad("MOE3 Panel destination changed")); }
        builder.add_panel_payout(payload, amount)?;
    }
    if let Some((_, plan)) = service {
        for (payee, amount) in plan.payments(receipt.bft) {
            builder.add_panel_payout(payee, amount)?;
        }
    }
    if let Some(trade) = quote {
        install_market(builder, point.block, &mut receipt, trade)?;
    } else {
        let (digest, bytes) = reservation.checkpoint();
        let pending = PendingMarket { claim: reference.claim, source_root: reservation.source_point().1,
            reservation_digest: digest, reservation_bytes: bytes, offer: slot.quote, anchor: award.anchor_market };
        builder.write_kernel_row_encoded_v1(TABLE, RETRY, Some(&pending))?;
    }
    receipt.check_conservation().map_err(bad)?;
    if qualified {
        builder.write_kernel_row_encoded_v1(TABLE, &row(b'G', reference.reservation.as_byte_slice()), Some(&(reference.claim, horizon)))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &claim, Some(&receipt))?;
    for k in uses { builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&reference.claim))?; }
    Ok(())
}

#[cfg(test)]
mod funding_tests {
    use super::*;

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
}
