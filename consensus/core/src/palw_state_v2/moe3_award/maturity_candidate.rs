//! Read-only v5 settlement nomination. Budget values belong to the caller.
//! No receipt write, funding debit or public activation is performed here.
use super::super::qf1_terminal_court::{EconomicAnchorRow, deferred_award_contract};
use super::*;
use std::collections::BTreeSet;

pub struct DeferredSettlementCandidate {
    pub(super) claim: Hash64,
    pub(super) award: Hash64,
    pub(super) subject: Hash64,
    pub(super) contract: Hash64,
    pub(super) reference: Moe2AwardReference,
    pub(super) funding: IssuedFunding,
    pub(super) original_coinbase: u64,
    pub(super) remainder: u64,
    pub(super) observed_at: Hash64,
    receipt: AwardReceipt,
    locked: LockedAward,
}

impl DeferredSettlementCandidate {
    /// Check the composed candidate UTXO entry, including mergeset spends, before a journalled debit.
    pub fn outpoint(&self) -> crate::tx::TransactionOutpoint {
        self.funding.outpoint
    }

    pub fn matches_custody(
        &self,
        genesis: Hash64,
        actual: crate::tx::TransactionOutpoint,
        entry: &crate::tx::UtxoEntry,
    ) -> bool {
        actual == self.outpoint()
            && entry.is_coinbase
            && entry.amount == self.funding.output_value
            && entry.script_public_key == deferred_source_script(genesis, self.reference)
    }
}

fn fits_anchor_budget(supplied: usize, depth: u64, budget: usize) -> bool {
    supplied <= budget && depth != 0 && u64::try_from(supplied) == Ok(depth)
}

/// The candidate's immediate selected edge is established by the local GHOSTDAG
/// context. Its own hash may not yet be in the reachability store.
pub(super) fn on_candidate_chain(
    lower: Hash64,
    upper: Hash64,
    selected_parent: Hash64,
    candidate: Hash64,
    stored: &mut impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
) -> Result<bool, &'static str> {
    if lower == upper {
        return Ok(true);
    }
    if lower == candidate {
        return Ok(false);
    }
    let end = if upper == candidate {
        selected_parent
    } else {
        upper
    };
    if lower == end {
        Ok(true)
    } else {
        stored(lower, end)
    }
}

pub(super) use super::super::qf1_terminal_court::AnchorSelection;

impl PalwChainStateV2 {
    /// Inspect the selected parent's ordinal index from newest to oldest. Use
    /// candidate Court state so a resolved or newly filed case takes effect now.
    /// Incomplete is not a monetary or header-validity decision.
    pub(super) fn select_deferred_anchors(
        &self,
        parent: &Self,
        selected_parent: Hash64,
        candidate: Hash64,
        claim: Hash64,
        read_budget: usize,
        max_locked_bytes: usize,
        mut ancestry: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
    ) -> Result<AnchorSelection, &'static str> {
        let opening = parent
            .kernel_route
            .as_ref()
            .ok_or("missing anchor selection parent")?;
        let current = self
            .last_point()
            .ok_or("missing anchor selection candidate")?;
        if current.block != candidate
            || candidate == selected_parent
            || parent
                .last_point()
                .is_none_or(|p| p.block != selected_parent)
        {
            return Err("anchor selection differs from selected edge");
        }
        let Some(locked) = opening.aux.get(&(TABLE, row(b'L', claim.as_byte_slice()))) else {
            return Ok(AnchorSelection::Insufficient);
        };
        if locked.len() > max_locked_bytes {
            return Ok(AnchorSelection::Incomplete);
        }
        let lock = LockedAward::decode_bounded(locked, max_locked_bytes)?;
        let terms =
            deferred_award_contract(opening, claim).ok_or("missing anchor depth contract")?;
        if terms.policy_digest != lock.policy || terms.economic_depth == 0 {
            return Err("anchor selection differs from original custody contract");
        }
        let award = parent
            .moe3_award_receipt(claim)
            .ok_or("missing anchor selection award")?;
        if award.market_terminal.is_some()
            || super::maturity::gc2_maturity_pending(parent, self, claim)?
            || !self.qf1_same_v5_final_contract(parent, claim)?
            || !self.qf1_v5_release_court_ready(claim, current.daa_score)?
        {
            return Ok(AnchorSelection::Insufficient);
        }
        let mut claims = BTreeSet::new();
        let mut blocks = BTreeSet::new();
        parent.qf1_select_economic_anchor_rows(
            lock.award_blue,
            terms.economic_depth,
            read_budget,
            |row| {
                if row.ordinal == 0
                    || row.claim == claim || row.block == award.block
                    || row.daa < lock.award_daa || row.daa > current.daa_score
                    || !super::maturity_progress::anchor_ready(parent, self, row, current.daa_score)?
                    || !on_candidate_chain(
                        award.block,
                        row.block,
                        selected_parent,
                        candidate,
                        &mut ancestry,
                    )?
                    || !on_candidate_chain(
                        row.block,
                        selected_parent,
                        selected_parent,
                        candidate,
                        &mut ancestry,
                    )?
                {
                    return Ok(false);
                }
                if !claims.insert(row.claim) || !blocks.insert(row.block) {
                    return Err("duplicate selected G14 anchor identity");
                }
                Ok(true)
            },
        )
    }
}

impl PalwChainStateV2 {
    /// Called on post-Court, post-frontier state. selected_parent comes from
    /// candidate GHOSTDAG, never from a submitted nomination.
    pub(in crate::palw_state_v2) fn deferred_settlement_candidate(
        &self,
        parent: &Self,
        selected_parent: Hash64,
        candidate_block: Hash64,
        claim: Hash64,
        nominated_slot: u64,
        anchors: &[EconomicAnchorRow],
        max_anchors: usize,
        max_locked_bytes: usize,
        ancestor: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
    ) -> Result<Option<DeferredSettlementCandidate>, &'static str> {
        self.settlement_candidate_with_evidence(parent, selected_parent, candidate_block, claim, nominated_slot,
            anchors, max_anchors, max_locked_bytes, None, false, ancestor)
    }

    pub(super) fn settlement_candidate_with_evidence(
        &self,
        parent: &Self,
        selected_parent: Hash64,
        candidate_block: Hash64,
        claim: Hash64,
        nominated_slot: u64,
        anchors: &[EconomicAnchorRow],
        max_anchors: usize,
        max_locked_bytes: usize,
        confirmation: Option<&super::gc2_confirmation::Gc2ConfirmedDescendantsV1>,
        issued_gc2: bool,
        mut ancestor: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
    ) -> Result<Option<DeferredSettlementCandidate>, &'static str> {
        let is_gc2 = confirmation.is_some() || issued_gc2;
        if !is_gc2 && (anchors.is_empty() || anchors.len() > max_anchors) {return Ok(None)}
        let opening = parent
            .kernel_route
            .as_ref()
            .ok_or("missing nomination parent")?;
        let route = self.kernel_route.as_ref().ok_or("missing maturity state")?;
        let point = self.last_point().ok_or("missing maturity point")?;
        if parent
            .last_point()
            .is_none_or(|p| p.block != selected_parent)
            || candidate_block != point.block
            || selected_parent == point.block
        {
            return Err("wrong selected maturity parent");
        }
        if is_gc2 != super::maturity::gc2_maturity_pending(parent,self,claim)? {
            return Ok(None);
        }
        if let Some(proof)=confirmation {
            proof.check_candidate(parent,self,claim).map_err(|_|"GC2 settlement witness belongs to another candidate")?;
        }
        if is_gc2 {
            let source=self.gc2_original_source(claim).map_err(|_|"invalid GC2 settlement source")?.ok_or("missing GC2 settlement source")?;
            if !crate::palw_gc2::registration::funds_court_fault(source.version)
                || self.gc2_consensus_fault_receipt(source.work.protocol_profile).map_err(|_|"invalid GC2 Court fault")?.is_some() {return Ok(None)}
            if issued_gc2 {
                let terms=deferred_award_contract(opening,claim).ok_or("missing issued GC2 maturity terms")?;
                if !super::maturity_receipt::MaturityReceipt::read(opening,claim,terms.economic_depth)?.is_some_and(|r| r.version==2) {
                    return Err("missing previously issued GC2 maturity receipt");
                }
            }
        }
        let lk = (TABLE, row(b'L', claim.as_byte_slice()));
        let Some(parent_lock) = opening.aux.get(&lk) else {
            return Ok(None);
        };
        let Some(current_lock) = route.aux.get(&lk) else {
            return Ok(None);
        };
        if parent_lock.len() > max_locked_bytes || current_lock.len() > max_locked_bytes {
            return Ok(None);
        }
        let terms =
            deferred_award_contract(opening, claim).ok_or("missing original deferred terms")?;
        if !is_gc2 && !fits_anchor_budget(anchors.len(), terms.economic_depth, max_anchors) {
            return Ok(None);
        }
        if deferred_award_contract(route, claim) != Some(terms) || parent_lock != current_lock {
            return Err("custody contract changed");
        }
        for tag in [b'r', b'U'] {
            let k = (TABLE, row(tag, claim.as_byte_slice()));
            let bytes = opening
                .aux
                .get(&k)
                .ok_or("missing parent award or funding")?;
            if bytes.len() > max_locked_bytes || route.aux.get(&k) != Some(bytes) {
                return Err("award or funding changed");
            }
        }
        let receipt = self
            .moe3_award_receipt(claim)
            .ok_or("missing original award")?;
        let funding = self
            .moe3_issued_funding(claim)
            .ok_or("missing original funding")?;
        let locked = LockedAward::decode_bounded(current_lock, max_locked_bytes)?;
        super::maturity_receipt::check_opening(route, claim, &locked, &receipt, &funding)?;
        if locked.policy != terms.policy_digest
            || self.qf1_post_final_subject(claim) != Some(locked.subject)
            || !on_candidate_chain(
                receipt.block,
                selected_parent,
                selected_parent,
                candidate_block,
                &mut ancestor,
            )?
        {
            return Err("award differs from selected custody");
        }
        for owner_key in [
            funding_owner_key(funding.outpoint),
            row(b's', receipt.source.as_byte_slice()),
        ] {
            if opening.aux_row::<Hash64>(TABLE, &owner_key) != Some(claim)
                || route.aux_row::<Hash64>(TABLE, &owner_key) != Some(claim)
            {
                return Err("funding or work ownership differs from award");
            }
        }
        for state in [parent, self] {
            let owns = state.award_owns_consumption_at(claim, &funding.attempt, receipt.work, |source| Moe2AwardReference {
                claim, attempt: funding.attempt, close: source.work.execution_anchor, slot: nominated_slot,
                reservation: receipt.reservation,
            }).map_err(|_| "invalid selected award consumption")?;
            if !owns { return Err("funding or work ownership differs from award"); }
        }
        let clock = self
            .qf1_deadlines(claim)
            .ok_or("missing original award clock")?;
        if parent.qf1_deadlines(claim) != Some(clock)
            || award_permit_horizon(opening, claim, receipt.reservation)?
                != Some(clock.liability_until)
            || award_permit_horizon(route, claim, receipt.reservation)?
                != Some(clock.liability_until)
        {
            return Err("missing original consumed Ticket");
        }
        if !self.qf1_same_v5_final_contract(parent, claim)? {
            return Err("original signed Final contract changed");
        }
        if !self.qf1_v5_release_court_ready(claim, point.daa_score)? {
            return Ok(None);
        }
        // Economic frontier evidence must already be fixed before the header
        // commitment/nonce. Current Court still rechecks every Claim below.
        if !is_gc2 {
            let origin = parent.qf1_g14_final_position(claim)?;
            if origin != self.qf1_g14_final_position(claim)? || origin.subject != locked.subject
                || origin.blue > locked.award_blue || origin.daa > locked.award_daa {
                return Err("G14 Final position changed or exceeds its award");
            }
            if !parent_maturity_frontier_ready(parent, receipt.block, locked.award_blue, selected_parent, &mut ancestor)? {
                return Ok(None);
            }
            // New progress cannot help this release, but a conviction may
            // already have moved the previously sufficient frontier back.
            let (blue, block) = self.safe_frontier();
            if blue < locked.award_blue || (blue == locked.award_blue && block != receipt.block)
                || block == Hash64::default() {
                return Ok(None);
            }
            if (blue, block) != parent.safe_frontier()
                && (!on_candidate_chain(receipt.block, block, selected_parent, candidate_block, &mut ancestor)?
                    || !on_candidate_chain(block, candidate_block, selected_parent, candidate_block, &mut ancestor)?) {
                return Ok(None);
            }
        }
        let mut ordinals = BTreeSet::new();
        let mut claims = BTreeSet::new();
        let mut blocks = BTreeSet::new();
        for anchor in anchors {
            if anchor.ordinal == 0
                || anchor.claim == claim || anchor.block == receipt.block
                || anchor.blue <= locked.award_blue
                || anchor.daa < locked.award_daa || anchor.daa > point.daa_score
                || !ordinals.insert(anchor.ordinal)
                || !claims.insert(anchor.claim)
                || !blocks.insert(anchor.block)
                || !super::maturity_progress::anchor_ready(parent, self, anchor, point.daa_score)?
                || !ancestor(receipt.block, anchor.block)?
                || !on_candidate_chain(
                    anchor.block,
                    selected_parent,
                    selected_parent,
                    candidate_block,
                    &mut ancestor,
                )?
            {
                return Ok(None);
            }
        }
        // The source issuance version is independent of v5 Court custody.
        // Even before the v2 burn cut the Original committed its own close,
        // the registration consent and its selected per-slot intake row.
        let close = parent
            .qf1_source_close(claim)
            .ok_or("missing selected EXEC close")?;
        if self.qf1_source_close(claim) != Some(close)
            || funding
                .expiry_close_slot
                .is_some_and(|stored| stored != (close, nominated_slot))
        {
            return Err("v5 settlement selected another EXEC close or reservation slot");
        }
        for state in [parent, self] {
            let Some((winner, intake)) = state
                .qf1_original_for_slot(close, nominated_slot)
                .map_err(|_| "invalid certified Original intake")?
            else {
                return Ok(None);
            };
            let (_, registered) = state
                .qf1_signed_local_registration(claim)
                .ok_or("missing signed registration")?;
            if winner != claim
                || intake.registration != registered
                || intake.funding_ref.as_bytes()
                    != Moe2ExecSlot::consent_ref(registered.as_bytes(), nominated_slot)
                || state.qf1_original_receipt(claim)
                    != Some((intake.original_block, intake.deadline))
            {
                return Ok(None);
            }
        }
        let reference = Moe2AwardReference {
            claim,
            attempt: funding.attempt,
            close,
            slot: nominated_slot,
            reservation: receipt.reservation,
        };
        Ok(Some(DeferredSettlementCandidate {
            claim,
            award: receipt.block,
            subject: locked.subject,
            contract: terms.policy_digest,
            reference,
            funding,
            original_coinbase: receipt.coinbase,
            remainder: locked.output_remainder,
            observed_at: point.block,
            receipt,
            locked,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nomination_budget_requires_exact_positive_original_depth() {
        assert!(fits_anchor_budget(30, 30, 30));
        for (supplied, depth, limit) in [
            (29, 30, 30),
            (31, 30, 30),
            (30, 30, 29),
            (0, 0, 30),
            (usize::MAX, 1, 30),
        ] {
            assert!(!fits_anchor_budget(supplied, depth, limit));
        }
    }
    #[test]
    fn oversized_nomination_does_not_read_state_or_history() {
        let state = PalwChainStateV2::genesis();
        let h = Hash64::from_u64_word;
        let row = EconomicAnchorRow {
            ordinal: 1,
            claim: h(1),
            subject: h(2),
            block: h(3),
            daa: 4,
            blue: 5,
        };
        let result = state.deferred_settlement_candidate(
            &state,
            h(4),
            h(6),
            h(5),
            0,
            &[row, row],
            1,
            128,
            |_, _| panic!("history read"),
        );
        assert!(matches!(result, Ok(None)));
    }
}

/// Distinct source legs. Verification and BFT fees come from the allocated
/// coinbase. Transaction fees and any other excess were never in that budget.
pub struct DeferredCashPlan {
    pub market: u64,
    pub service: u64,
    pub unplanned_bft: u64,
    pub source_excess: u64,
}

impl DeferredCashPlan {
    fn checked(
        input: u64,
        coinbase: u64,
        market: u64,
        service: u64,
        unplanned_bft: u64,
        source_excess: u64,
    ) -> Result<Self, &'static str> {
        if market
            .checked_add(service)
            .and_then(|n| n.checked_add(unplanned_bft))
            != Some(coinbase)
            || coinbase.checked_add(source_excess) != Some(input)
        {
            return Err("deferred source, payments and retained residual do not balance");
        }
        Ok(Self {
            market,
            service,
            unplanned_bft,
            source_excess,
        })
    }

    pub fn debit(&self) -> Option<u64> {
        self.market.checked_add(self.service)
    }
    pub fn retained(&self) -> Option<u64> {
        self.source_excess.checked_add(self.unplanned_bft)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ExpiryDisposition {
    KeepAtSource,
    BurnMarketOnly,
}

fn expiry_disposition(issued: Option<(Hash64, u64)>) -> ExpiryDisposition {
    match issued {
        Some(_) => ExpiryDisposition::BurnMarketOnly,
        None => ExpiryDisposition::KeepAtSource,
    }
}

#[test]
fn pre_cut_issuance_keeps_expired_market_cash_under_v5_custody() {
    assert_eq!(expiry_disposition(None), ExpiryDisposition::KeepAtSource);
    assert_eq!(
        expiry_disposition(Some((Hash64::default(), 0))),
        ExpiryDisposition::BurnMarketOnly
    );
}
pub enum DeferredMarketPlan {
    Fill {
        before: MarketAmounts,
        quote: crate::palw_model_market_v1::moe3::MarketQuote,
    },
    Expire,
}

/// A value plan only. The original custody script cannot be passed to the
/// existing v2 service/reserve debit. No remainder script, outpoint ID, or
/// journal key is chosen by this reader.
pub struct DeferredAccountingPlan {
    pub claim: Hash64,
    pub award: Hash64,
    pub subject: Hash64,
    pub policy: Hash64,
    pub at: Hash64,
    pub original: crate::tx::TransactionOutpoint,
    pub reference: Moe2AwardReference,
    pub input: u64,
    pub cash: DeferredCashPlan,
    pub service_payments: Vec<(Hash64, u64)>,
    pub market: DeferredMarketPlan,
    pub receipt_after: AwardReceipt,
}

impl LockedAward {
    /// Local half of terminal v5 restoration. The caller still has to verify
    /// the terminal's selected maturity/frontier and the coupled UTXO effect.
    /// Keep strict snapshot dispatch unchanged until both halves are available.
    pub(in crate::palw_state_v2) fn check_terminal_fill_opening(
        &self,
        route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
        claim: Hash64,
        terminal: &AwardReceipt,
        funding: &IssuedFunding,
        terminal_daa: u64,
    ) -> Result<(), &'static str> {
        terminal.check_conservation()?;
        terminal.check_market_terminal_daa(terminal_daa)?;
        if terminal
            .market_terminal
            .is_none_or(|block| block == terminal.block)
            || terminal.gross_atoms == 0
            || terminal.unallocated_cash != 0
            || terminal.bft_paid != self.bft_service_planned
            || terminal_daa < self.award_daa
            || terminal_daa < self.market.offer.valid_from
        {
            return Err("terminal v5 market fill differs from source admission");
        }
        // The mutable market fields are validated above. All original contract
        // fields, the checkpointed allocation and service recipients remain bound
        // through the original custody check.
        let opening = AwardReceipt {
            bft_paid: false,
            market_terminal: None,
            gross_atoms: 0,
            lp_atoms: 0,
            miner_atoms: 0,
            unallocated_cash: 0,
            ..terminal.clone()
        };
        self.check(route, claim, &opening, funding)
    }
}

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn plan_deferred_settlement(
        &self,
        parent: &Self,
        selected_parent: Hash64,
        candidate_block: Hash64,
        claim: Hash64,
        nominated_slot: u64,
        anchors: &[EconomicAnchorRow],
        max_anchors: usize,
        max_locked_bytes: usize,
        genesis: Hash64,
        current_protocol_cut: Option<u64>,
        ancestry: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
        composed_utxo: impl FnOnce(crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
    ) -> Result<Option<DeferredAccountingPlan>, PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let Some(candidate) = self
            .deferred_settlement_candidate(
                parent,
                selected_parent,
                candidate_block,
                claim,
                nominated_slot,
                anchors,
                max_anchors,
                max_locked_bytes,
                ancestry,
            )
            .map_err(bad)?
        else {
            return Ok(None);
        };
        let out = candidate.outpoint();
        let Some(entry) = composed_utxo(out) else {
            return Ok(None);
        };
        if !candidate.matches_custody(genesis, out, &entry) {
            return Err(bad(
                "deferred settlement custody differs from composed UTXO",
            ));
        }
        let point = self.last_point().ok_or(bad("missing maturity point"))?;
        let issuance_policy = candidate.funding.expiry_close_slot;
        let mut receipt = candidate.receipt;
        let locked = candidate.locked;
        let pending = &locked.market;
        let market_cash = receipt
            .purchase
            .checked_add(receipt.lp_cash)
            .ok_or(bad("deferred market cash overflow"))?;
        let service = locked
            .service
            .iter()
            .try_fold(0u64, |n, (_, amount)| n.checked_add(*amount))
            .ok_or(bad("deferred service overflow"))?;
        let retained_bft = if locked.bft_service_planned {
            0
        } else {
            receipt.bft
        };
        let cash = DeferredCashPlan::checked(
            entry.amount,
            receipt.coinbase,
            market_cash,
            service,
            retained_bft,
            locked.output_remainder,
        )
        .map_err(bad)?;
        let market = if point.daa_score > receipt.deadline {
            // RFC-0016 §9.1 preserves pre-cut unallocated cash at source.
            // It cannot authorize a v2 expiry burn or a full-source debit.
            if expiry_disposition(issuance_policy) == ExpiryDisposition::KeepAtSource {
                return Ok(None);
            }
            receipt.unallocated_cash = market_cash;
            DeferredMarketPlan::Expire
        } else {
            if point.daa_score < pending.offer.valid_from
                || !self.market_retry_authorized(
                    claim,
                    &receipt,
                    point.daa_score,
                    current_protocol_cut,
                )?
            {
                return Ok(None);
            }
            let live = self
                .read_moe3_market(receipt.model)?
                .ok_or(bad("missing settlement market"))?;
            let book = pending.checked_source(&receipt).map_err(bad)?;
            let source = book
                .get(receipt.source)
                .ok_or(bad("missing source reservation"))?;
            let Some(quote) = market_quote(source, &pending.offer, &pending.anchor, &live, true)?
            else {
                return Ok(None);
            };
            if live.real_cash.checked_add(u128::from(market_cash)) != Some(quote.after.real_cash) {
                return Err(bad("deferred quote reserve differs from source debit"));
            }
            self.position_value::<u128>(&position(receipt.model, receipt.miner))?
                .checked_add(quote.miner_atoms)
                .ok_or(bad("deferred miner POSITION would overflow"))?;
            receipt.gross_atoms = quote.gross_atoms;
            receipt.lp_atoms = quote.lp_atoms;
            receipt.miner_atoms = quote.miner_atoms;
            DeferredMarketPlan::Fill {
                before: live,
                quote,
            }
        };
        receipt.market_terminal = Some(point.block);
        receipt.bft_paid = locked.bft_service_planned;
        receipt
            .check_market_terminal_daa(point.daa_score)
            .map_err(bad)?;
        receipt.check_conservation().map_err(bad)?;
        if matches!(&market, DeferredMarketPlan::Fill { .. }) {
            locked
                .check_terminal_fill_opening(
                    self.kernel_route
                        .as_ref()
                        .ok_or(bad("missing maturity state"))?,
                    claim,
                    &receipt,
                    &candidate.funding,
                    point.daa_score,
                )
                .map_err(bad)?;
        }
        Ok(Some(DeferredAccountingPlan {
            claim,
            award: candidate.award,
            subject: candidate.subject,
            policy: candidate.contract,
            at: candidate.observed_at,
            original: out,
            reference: candidate.reference,
            input: entry.amount,
            cash,
            market,
            service_payments: locked.service,
            receipt_after: receipt,
        }))
    }
}

#[cfg(test)]
mod accounting_tests {
    use super::*;
    #[test]
    fn projected_candidate_uses_its_known_selected_edge_without_index_lookup() {
        let h = Hash64::from_u64_word;
        let (parent, child) = (h(3), h(4));
        let mut oracle = |a, b| {
            assert_ne!(a, child);
            assert_ne!(b, child);
            Ok(a == h(1) && b == parent)
        };
        assert!(on_candidate_chain(h(1), child, parent, child, &mut oracle).unwrap());
        assert!(on_candidate_chain(parent, child, parent, child, &mut oracle).unwrap());
        assert!(!on_candidate_chain(child, parent, parent, child, &mut oracle).unwrap());
        assert!(!on_candidate_chain(h(2), child, parent, child, &mut oracle).unwrap());
    }

    #[test]
    fn deferred_fill_or_expiry_preserves_original_fee_and_unplanned_bft() {
        for (service, bft, debit, remaining) in [(10, 0, 100, 7), (5, 5, 95, 12)] {
            let cash = DeferredCashPlan::checked(107, 100, 90, service, bft, 7).unwrap();
            assert_eq!(cash.debit(), Some(debit));
            assert_eq!(cash.retained(), Some(remaining));
            assert_eq!(debit + remaining, 107);
        }
        assert!(DeferredCashPlan::checked(107, 100, 90, 10, 5, 2).is_err());
        assert!(DeferredCashPlan::checked(u64::MAX, u64::MAX, u64::MAX, 1, 0, 0).is_err());
    }
}

fn parent_maturity_frontier_ready(
    parent:&PalwChainStateV2,award:Hash64,award_blue:u64,selected_parent:Hash64,
    ancestry:&mut impl FnMut(Hash64,Hash64)->Result<bool,&'static str>,
)->Result<bool,&'static str>{
    let (blue,frontier)=parent.safe_frontier();
    Ok(frontier!=Hash64::default() && blue>=award_blue && (blue!=award_blue || frontier==award)
        && (award==frontier || ancestry(award,frontier)?)
        && (frontier==selected_parent || ancestry(frontier,selected_parent)?))
}

#[cfg(test)]
mod parent_frontier_tests {
    use super::*;
    #[test]
    fn candidate_only_frontier_progress_cannot_release_source(){
        let h=Hash64::from_u64_word;
        let mut parent=PalwChainStateV2::genesis();
        parent.safe_frontier_blue_score=19;
        parent.safe_frontier=h(1);
        let mut candidate=parent.clone();
        candidate.safe_frontier_blue_score=21;
        candidate.safe_frontier=h(3);
        let mut history=|a,b|Ok([(h(2),h(3)),(h(3),h(4))].contains(&(a,b)));
        assert!(!parent_maturity_frontier_ready(&parent,h(2),20,h(4),&mut history).unwrap());
        assert!(parent_maturity_frontier_ready(&candidate,h(2),20,h(4),&mut history).unwrap());
        // Once this frontier is in the parent, only retained block IDs are
        // queried; no proposed nonce/header hash participates.
        parent.safe_frontier_blue_score=21;
        parent.safe_frontier=h(3);
        assert!(parent_maturity_frontier_ready(&parent,h(2),20,h(4),&mut |a,b|{
            assert!([h(2),h(3),h(4)].contains(&a));
            assert!([h(2),h(3),h(4)].contains(&b));
            history(a,b)
        }).unwrap());
    }
}
