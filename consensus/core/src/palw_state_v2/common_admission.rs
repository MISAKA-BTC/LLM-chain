//! Selected-branch RFC-0007 opening, decision and registration rows.
use super::qf1_terminal_court::{TABLE, key};
use super::*;
use crate::palw_model_market_v1::moe3::MarketAmounts;
use crate::palw_tb1::mad2_admission::{self, AdmissionDecision, AdmissionProposal};

use crate::palw_tb1::mad2_admission::{retirement, review};

// Bound for the isolated MAD2CM1 profile, in DAA units.
const PRIVATE_REVIEW_LIMIT: u64 = 64;

fn retirement_key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

// Selected-chain indices for decisions made under the current cut. The immutable
// decision row is retained for historical claims and opposing-quorum evidence.
pub(super) const REGISTERED_HEX64_OPENING: &[u8] = b"MAD2/registered-hex64-opening/";
pub(super) const FROZEN_AUTHORITY: &[u8] = b"MAD2/frozen-authority/";
pub(super) const DECISION_WITNESS: &[u8] = b"MAD2/decision-witness/";
pub(super) const FIRST_DECISION: &[u8] = b"MAD2/first/";
pub(super) const CONFLICT: &[u8] = b"MAD2/conflict/";
pub(super) const LIVE_HEAD: &[u8] = b"MAD2/live/";
pub(super) const PRIOR_YES: &[u8] = b"MAD2/prior/";
pub(super) const NEXT_YES: &[u8] = b"MAD2/next/";

/// Selected-branch view. Earlier terminal decisions do not always have a reverse
/// index, so a closed historical opening can have an unknown result.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdmissionProposalStatus {
    pub anchor: Hash64,
    pub generation: u64,
    pub state: &'static str,
    pub deadline_exclusive: Option<u64>,
    pub decision_block: Option<Hash64>,
    #[serde(skip)]
    pub opposing_quorums: Option<(Hash64, Hash64)>,
}

#[derive(Clone, Debug)]
pub struct Mad2BallotDuty {
    pub operator: Hash64,
    pub bond: PalwBondKeyV2,
    pub deadline_exclusive: u64,
    pub yes_signature: Option<Vec<u8>>,
    pub no_signature: Option<Vec<u8>>,
}

/// One member's signature in a decision retained by a verified branch.
pub struct Mad2SignedVote {
    decision: AdmissionDecision,
    authority: crate::palw_tb1::mad2_authority::AdmissionAuthorityReceipt,
    slot: u32,
    signature: Vec<u8>,
}

impl Mad2SignedVote {
    pub fn slot(&self) -> u32 { self.slot }

    pub fn signature(&self) -> &[u8] { &self.signature }

    pub fn decision(&self) -> &AdmissionDecision { &self.decision }

    pub fn authority(&self) -> crate::palw_tb1::mad2_authority::AdmissionAuthorityReceipt { self.authority }

    pub fn signed_digest(&self) -> [u8; 64] {
        mad2_admission::ballot(self.decision.proposal.commitment(self.authority), self.decision.anchor, self.decision.yes)
    }

    /// Compare records from independently verified branch states, including
    /// two different case anchors competing for a single model generation.
    pub fn conflicts_with(&self, other: &Self) -> bool {
        self.slot == other.slot
            && self.decision.proposal.vote_key(self.authority) == other.decision.proposal.vote_key(other.authority)
            && self.signed_digest() != other.signed_digest()
    }
}

impl PalwChainStateV2 {
    pub fn bmr1_retirement(&self, model: Hash64) -> Option<retirement::Record> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &retirement_key(b"BMR1/retired-model/", model))
    }

    fn retired_artifact(&self, root: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, retirement_key(b"BMR1/retired-root/", root))))
    }

    pub fn retirement_review(&self, model: Hash64) -> Option<review::Record> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'Y', &model.as_bytes()))
    }

    pub fn bmr1_opening_assets(&self, case_id: Hash64) -> Option<crate::palw_bmr1::OpeningAssets> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'Z', &case_id.as_bytes()))
    }

    pub fn bmr1_review_collateral(&self, case_id: Hash64, daa: u64) -> Result<Option<crate::palw_bmr1::ReviewCollateral>, PalwStateV2Error> {
        let Some(opening) = self.bmr1_opening_assets(case_id) else { return Ok(None) };
        let record = opening.review;
        let terms = record.terms;
        if self.bmr1_retirement(terms.model).is_some() || !record.active(daa) || self.retirement_review(terms.model) != Some(record) {
            return Ok(None);
        }
        if terms.case_id != case_id || self.class(&terms.model).map(|r| r.artifact_root) != Some(terms.artifact)
            || self.moe3_market(terms.model) != Some(opening.market)
        {
            return Err(PalwStateV2Error::DeltaMismatch("BMR1 opening model or frozen pool changed"));
        }
        let pool = crate::palw_bmr1::PoolRetirement::from_live_market(opening.market)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid BMR1 frozen pool balances"))?;
        let mut lot_debits = Vec::new();
        let current_lots = self.visit_retirement_lots(terms.model, opening.lots.count, |debit| lot_debits.push(debit))?;
        if current_lots.registrant_sompi > opening.lots.registrant_sompi || current_lots.mining_sompi > opening.lots.mining_sompi {
            return Err(PalwStateV2Error::DeltaMismatch("BMR1 outstanding collateral exceeds opening scope"));
        }
        let mut receipt_cancellations = Vec::new();
        let receipts = self.collect_bmr1_receipt_scope(terms.model, bmr1::review_hold::PRIVATE_UNWIND_UNITS, Some(&mut receipt_cancellations))?;
        let point = self.last_point().ok_or(PalwStateV2Error::DeltaMismatch("BMR1 review has no selected point"))?;
        Ok(Some(crate::palw_bmr1::ReviewCollateral { parent: point.block, parent_daa: point.daa_score, state_root: self.state_root(), opening, pool, current_lots, lot_debits, receipts, receipt_cancellations }))
    }

    fn review_context(&self, terms: &review::Terms, max_review_daa: u64) -> Option<review::Context> {
        let model = terms.model;
        self.moe3_market(model)?;
        Some(review::Context {
            model,
            artifact: self.class(&model)?.artifact_root,
            retired: self.model_line(&model).is_some_and(|line| line.retired_daa.is_some()),
            previous: self.retirement_review(model),
            case_opening: self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'y', &terms.case_id.as_bytes())),
            max_review_daa,
        })
    }

    pub fn common_model_mining_authorized(&self, model: Hash64, daa: u64) -> bool {
        self.model_mining_authorized_at_cut(model, daa, None)
    }

    pub fn model_mining_authorized_at_cut(&self, model: Hash64, daa: u64, cut: Option<u64>) -> bool {
        self.model_authorized_at_cut(model, daa, cut) && !self.retirement_review(model).is_some_and(|r| r.active(daa))
    }

    /// Resolve the immutable registration and active execution contract on this branch.
    /// The profile binds the full ruleset, including its activation schedule.
    pub fn model_safety_scope(&self, model: Hash64, params: &crate::config::params::Params, daa: u64) -> Option<(Hash64, Hash64)> {
        use sha3::{Digest, Sha3_512};
        let rules = params.consensus_params_id();
        let profile = Hash64::from_bytes(Sha3_512::digest(rules.as_bytes()).into());
        let kernel = mad2_admission::registration::active_kernel(params, daa)?;
        let artifact = self.class(&model)?.artifact_root;
        let mut rule = Sha3_512::new().chain_update(b"MISAKA/MODEL_SAFETY/execution-scope/v1")
            .chain_update(model.as_bytes()).chain_update(artifact.as_bytes()).chain_update(kernel.as_bytes());
        if let Some(vote) = self.effective_admission_at_cut(model, daa, params.palw_current_protocol_cut()) {
            rule.update([1]);
            rule.update(vote.proposal.registration_ref.as_bytes());
            rule.update(vote.proposal.descriptor.as_bytes());
            rule.update(vote.proposal.generation.to_be_bytes());
        } else {
            let genesis: Hash64 = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'z', &model.as_bytes()))?;
            if genesis != artifact { return None; }
            rule.update([0]);
            rule.update(params.genesis.hash.as_bytes());
        }
        Some((profile, Hash64::from_bytes(rule.finalize().into())))
    }

    pub fn model_safety_signing_scope(&self, control: &mad2_admission::control::Control, params: &crate::config::params::Params)
        -> Option<(Hash64, Hash64)> {
        let point = self.last_point()?;
        let authority = self.mad2_admission_authority()?;
        let profile = params.mainnet_model_profile_at(point.daa_score)?;
        if authority.policy != control.policy || control.version != authority.version || point.block != control.parent
            || point.daa_score >= control.deadline || control.deadline > profile.service_until_exclusive { return None; }
        self.safety_next(control)?;
        self.model_safety_scope(control.model, params, point.daa_score)
    }

    fn safety_next(&self, control: &mad2_admission::control::Control) -> Option<u64> {
        let model = control.model;
        if self.class(&model)?.artifact_root != control.artifact {
            return None;
        }
        let route = self.kernel_route.as_ref()?;
        let head: Option<(Hash64, u64, u64)> = route.aux_row(TABLE, &key(b's', &model.as_bytes()));
        if head.map(|h| h.0) != control.predecessor || head.map_or(0, |h| h.1).checked_add(1)? != control.sequence {
            return None;
        }
        let count = head.map_or(0, |h| h.2);
        match control.action {
            mad2_admission::control::Action::Stop { .. } => count.checked_add(1),
            mad2_admission::control::Action::Release { stop } => {
                let (owner, active): (Hash64, bool) = route.aux_row(TABLE, &key(b't', &stop.as_bytes()))?;
                (owner == model && active).then_some(())?;
                count.checked_sub(1)
            }
        }
    }

    pub fn common_model_stopped(&self, model: Hash64) -> bool {
        let safety: Option<(Hash64, u64, u64)> =
            self.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, &key(b's', &model.as_bytes())));
        self.bmr1_retirement(model).is_some()
            || self.class(&model).is_some_and(|r| self.retired_artifact(r.artifact_root))
            || safety.is_some_and(|(_, _, count)| count > 0)
            || self.model_burn_receipt(model).is_some_and(|r| r.paused())
            || self.class(&model).is_some_and(|r| matches!(r.status, PalwClassStatusV2::Frozen { .. }))
            || self.model_line(&model).is_some_and(|r| r.retired_daa.is_some())
    }

    pub fn common_model_authorized(&self, model: Hash64) -> bool {
        self.model_authorized_at_cut(model, 0, None)
    }

    pub fn model_authorized_at_cut(&self, model: Hash64, daa: u64, cut: Option<u64>) -> bool {
        if self.common_model_stopped(model) {
            return false;
        }
        if self.effective_admission_at_cut(model, daa, cut).is_some_and(|vote| vote.yes && vote.proposal.model == model
            && self.class(&model).is_some_and(|row| row.artifact_root == vote.proposal.artifact_root)
            && (cut.is_some_and(|activation| daa < activation) || self.common_admission_conflict(vote.anchor).is_none())) {
            return true;
        }
        let genesis: Option<Hash64> = self.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &key(b'z', &model.as_bytes())));
        if genesis.is_some_and(|root| self.class(&model).is_some_and(|r| r.artifact_root == root)) {
            return true;
        }
        // Replay under an explicitly scheduled historical contract only.
        cut.is_some_and(|activation| daa < activation)
            && self.mad2_admission_authority().is_none()
            && self.class(&model).is_some_and(|r| matches!(r.status, PalwClassStatusV2::Active))
    }

    pub fn moe3_market(&self, model: Hash64) -> Option<MarketAmounts> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'n', &model.as_bytes()))
    }

    pub fn effective_common_admission(&self, model: Hash64) -> Option<AdmissionDecision> {
        self.effective_admission_at_cut(model, 0, None)
    }

    pub fn common_admission_decision(&self, accepted: Hash64) -> Option<AdmissionDecision> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'k', &accepted.as_bytes()))
    }

    fn admission_index<T: borsh::BorshDeserialize>(&self, prefix: &[u8], id: Hash64) -> Option<T> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &retirement_key(prefix, id))
    }

    /// The native opening was accepted as a disclosure for this already registered class.
    pub fn registered_hex64_opening_matches(&self, model: Hash64, anchor: Hash64) -> bool {
        self.admission_index::<Hash64>(REGISTERED_HEX64_OPENING, model) == Some(anchor)
    }

    fn live_admission_block(&self, model: Hash64) -> Option<Hash64> {
        self.admission_index::<Option<Hash64>>(LIVE_HEAD, model)
            .unwrap_or_else(|| self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'v', &model.as_bytes())))
    }

    pub fn effective_admission_at_cut(&self, model: Hash64, daa: u64, cut: Option<u64>) -> Option<AdmissionDecision> {
        self.effective_admission_receipt_at_cut(model, daa, cut).map(|(_, decision)| decision)
    }

    pub(crate) fn effective_admission_receipt_at_cut(&self, model: Hash64, daa: u64, cut: Option<u64>) -> Option<(Hash64, AdmissionDecision)> {
        let block = if cut.is_none_or(|at| daa >= at) {
            self.live_admission_block(model)?
        } else {
            self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'v', &model.as_bytes()))?
        };
        Some((block, self.common_admission_decision(block)?))
    }

    pub(crate) fn latest_admission_status(&self, model: Hash64, daa: u64) -> Option<AdmissionProposalStatus> {
        let route = self.kernel_route.as_ref()?;
        let (anchor, generation): (Hash64, u64) = route.aux_row(TABLE, &key(b'm', &model.as_bytes()))?;
        let opening: Option<AdmissionProposal> = route.aux_row(TABLE, &key(b'j', &anchor.as_bytes()));
        let decision = self.first_admission_decision(anchor);
        let opposing_quorums = self.common_admission_conflict(anchor);
        let state = if opposing_quorums.is_some() {
            "CONFLICT_HELD"
        } else if let Some((_, vote)) = decision {
            if vote.yes { "BFT_APPROVED" } else { "REJECTED_BY_VOTE" }
        } else if let Some(proposal) = opening {
            if daa < proposal.deadline_exclusive { "VOTING" } else { "EXPIRED_UNDECIDED" }
        } else {
            "HISTORICAL_OUTCOME_UNINDEXED"
        };
        Some(AdmissionProposalStatus {
            anchor, generation, state, opposing_quorums,
            deadline_exclusive: opening.or_else(|| decision.map(|(_, vote)| vote.proposal)).map(|proposal| proposal.deadline_exclusive),
            decision_block: decision.map(|(block, _)| block),
        })
    }

    pub fn common_admission_conflict(&self, anchor: Hash64) -> Option<(Hash64, Hash64)> {
        self.admission_index(CONFLICT, anchor)
    }

    pub fn frozen_admission_authority(&self, anchor: Hash64) -> Option<crate::palw_tb1::mad2_authority::AdmissionAuthorityReceipt> {
        self.admission_index(FROZEN_AUTHORITY, anchor)
    }

    pub fn mad2_signed_admission_vote(&self, block: Hash64, slot: u32) -> Option<Mad2SignedVote> {
        let decision = self.common_admission_decision(block)?;
        let authority = self.frozen_admission_authority(decision.anchor)?;
        let witness: Vec<u8> = self.admission_index(DECISION_WITNESS, block)?;
        let signature = crate::palw_tb1::mad2_quorum::Witness::decode(&witness)?.signature_for_slot(slot)?.to_vec();
        Some(Mad2SignedVote { decision, authority, slot, signature })
    }

    /// A missing signature means the retained quorums contain no vote by that
    /// seat. Only a published signature establishes a YES or NO.
    pub fn mad2_ballot_duty(&self, anchor: Hash64, slot: u32) -> Option<Mad2BallotDuty> {
        let authority = self.frozen_admission_authority(anchor)?;
        let (operator, bond, _, _) = self.mad2_service_seat(authority.block, slot)?;
        let first = self.first_admission_decision(anchor);
        let proposal: AdmissionProposal = if let Some((_, decision)) = first { decision.proposal } else {
            self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'j', &anchor.as_bytes()))?
        };
        let mut duty = Mad2BallotDuty {
            operator, bond, deadline_exclusive: proposal.deadline_exclusive, yes_signature: None, no_signature: None,
        };
        let (yes, no) = if let Some((yes, no)) = self.common_admission_conflict(anchor) {
            (Some(yes), Some(no))
        } else {
            (first.filter(|(_, v)| v.yes).map(|(b, _)| b), first.filter(|(_, v)| !v.yes).map(|(b, _)| b))
        };
        for (block, output) in [(yes, &mut duty.yes_signature), (no, &mut duty.no_signature)] {
            if let Some(block) = block {
                let witness: Vec<u8> = self.admission_index(DECISION_WITNESS, block)?;
                *output = crate::palw_tb1::mad2_quorum::Witness::decode(&witness)?.signature_for_slot(slot).map(<[u8]>::to_vec);
            }
        }
        Some(duty)
    }

    fn first_admission_decision(&self, anchor: Hash64) -> Option<(Hash64, AdmissionDecision)> {
        let block = self.admission_index(FIRST_DECISION, anchor)?;
        Some((block, self.common_admission_decision(block)?))
    }

    pub fn common_admission_pending(&self, anchor: Hash64, daa: u64) -> Option<AdmissionProposal> {
        let route = self.kernel_route.as_ref()?;
        let p: AdmissionProposal = route.aux_row(TABLE, &key(b'j', &anchor.as_bytes()))?;
        let (head, generation): (Hash64, u64) = route.aux_row(TABLE, &key(b'm', &p.model.as_bytes()))?;
        (head == anchor && generation == p.generation && daa < p.deadline_exclusive).then_some(p)
    }

    /// Generation permitted by the selected branch when opening a new model proposal.
    pub fn next_admission_generation(&self, model: Hash64, daa: u64) -> Option<u64> {
        let route = self.kernel_route.as_ref()?;
        let head: Option<(Hash64, u64)> = route.aux_row(TABLE, &key(b'm', &model.as_bytes()));
        match head {
            Some((anchor, generation)) if self.common_admission_pending(anchor, daa).is_none() => generation.checked_add(1),
            Some(_) => None,
            None => Some(1),
        }
    }

    /// Only the proposal and signed decision enter this journal. Registration and
    /// accounting must validate the candidate independently before consuming a YES.
    pub fn common_admission_update(
        &self,
        txs: &[crate::tx::Transaction],
        network: [u8; 64],
        daa: u64,
        params: &crate::config::params::Params,
        signed: impl FnOnce(&Self, &PalwConsensusObjectV2) -> bool,
    ) -> Option<([u8; 64], Qf1TerminalUpdate)> {
        if !params.palw_common_admission_active_at(daa) {
            return None;
        }
        crate::palw_tb1::candidate_carriage::transition_tag_for_profile(txs, true, true, false, params.mainnet_model_profile_at(daa).is_some()).ok()??;
        let authority = self.mad2_admission_authority()?;
        let route = self.kernel_route.as_ref()?;
        let profile = params.mainnet_model_profile_at(daa);
        if profile.is_some_and(|p| daa >= p.service_until_exclusive) { return None; }
        if profile.is_none_or(|p| p.service_grant)
            && let Some((authorization, marker)) = mad2_admission::service::Plan::verify(txs, network, authority, self.last_point()?.block, daa) {
            let plan = &authorization.plan;
            if profile.is_some_and(|p| plan.period.checked_add(1).and_then(|n| n.checked_mul(mad2_admission::service::PERIOD_DAA))
                .is_none_or(|end| end > p.service_until_exclusive)) || self.moe3_service_plan(plan.period).is_some() { return None; }
            if profile.is_some() && !plan.payees.iter().enumerate().all(|(slot, payee)|
                u32::try_from(slot).ok().and_then(|slot| self.mad2_service_seat(authority.block, slot))
                    .and_then(|(_, bond, _, _)| self.bond(&bond)).is_some_and(|bond| bond.payout_payload == *payee))
            { return None; }
            return Some((marker, Qf1TerminalUpdate::Moe3ServicePlan(authorization)));
        }
        if profile.is_none_or(|p| p.retirement_review_grant)
            && let Some(case) = review::verify(txs, network, authority, self.last_point()?.block, daa, |terms| self.review_context(terms, profile.map_or(PRIVATE_REVIEW_LIMIT, |p| p.max_retirement_review_daa)))
        {
            if profile.is_some_and(|p| case.deadline() > p.service_until_exclusive) { return None; }
            if let Some(model) = case.opening_model() {
                self.opening_lot_scope(model, daa)?;
                if txs.iter().flat_map(|tx| &tx.inputs).any(|input| self.bmr1_review_targets_funding(model, input.previous_outpoint)) {
                    return None;
                }
            }
            return Some((case.marker(), Qf1TerminalUpdate::RetirementReview(Box::new(case))));
        }
        if let Some(control) =
            mad2_admission::control::verify_inner(txs, network, authority, profile.map_or(authority.policy, |p| p.safety_assignment),
                self.last_point()?.block, daa, profile.map(|_| |control: &mad2_admission::control::Control|
                    self.model_safety_scope(control.model, params, daa)))
        {
            if profile.is_some_and(|p| control.control.deadline > p.service_until_exclusive) { return None; }
            self.safety_next(&control.control)?;
            return Some((control.marker, Qf1TerminalUpdate::ModelSafety(control)));
        }
        if let Some(p) = mad2_admission::opening(txs, authority, daa) {
            let seen: Option<Hash64> = route.aux_row(TABLE, &key(b'l', &p.proposal_id.as_bytes()));
            if profile.is_some_and(|profile| p.deadline_exclusive > profile.service_until_exclusive) || seen.is_some() || self.retired_artifact(p.artifact_root) || self.bmr1_retirement(p.model).is_some() {
                return None;
            }
            if p.generation != self.next_admission_generation(p.model, daa)? {
                return None;
            }
            let opening = mad2_admission::registration::compatible(&p, txs, params, self, daa, signed)?;
            return Some((p.commitment(authority), Qf1TerminalUpdate::CommonOpening(Box::new(p), opening)));
        }
        let current = params.palw_current_protocol_active_at(daa);
        let vote = mad2_admission::verify_scoped(|anchor| {
            let frozen = if profile.is_some() { self.frozen_admission_authority(anchor)? } else { authority };
            if let Some(p) = self.common_admission_pending(anchor, daa) {
                return Some((p, frozen));
            }
            if !current || self.common_admission_conflict(anchor).is_some() { return None; }
            let p = self.first_admission_decision(anchor)?.1.proposal;
            Some((p, frozen))
        }, network, daa, txs)?;
        if current && let Some((_, first)) = self.first_admission_decision(vote.anchor) {
            if first.proposal != vote.proposal || first.yes == vote.yes { return None; }
            return Some((vote.marker, Qf1TerminalUpdate::CommonConflict(Box::new(vote))));
        }
        if mad2_admission::registration::active_kernel(params, daa) != Some(vote.proposal.kernel_contract) {
            return None;
        }
        Some((vote.marker, Qf1TerminalUpdate::CommonDecision(Box::new(vote))))
    }
}

impl PalwChainStateV2 {
    /// Validate genesis rows before funding enrollment, using the same rules as the authority fold.
    pub fn check_admission_genesis_market(&self, model: Hash64, artifact: Hash64, migrate: bool) -> Result<(), PalwStateV2Error> {
        if migrate {
            let row = self.class(&model).ok_or(PalwStateV2Error::TirRegistrationRefused("missing genesis class"))?;
            if row.artifact_root != artifact || row.registrant_bond.is_some() || self.moe3_market(model).is_some() {
                return Err(PalwStateV2Error::TirRegistrationRefused("invalid or already initialized genesis market"));
            }
        } else {
            let row = self.class(&model).ok_or(PalwStateV2Error::TirRegistrationRefused("missing genesis registration"))?;
            if row.artifact_root != artifact || row.registrant_bond.is_some() || self.model_market(&model).is_some() {
                return Err(PalwStateV2Error::TirRegistrationRefused("genesis model differs from the initial manifest or requires market migration"));
            }
        }
        Ok(())
    }
}

pub(super) fn install_genesis_market(
    builder: &mut TransitionBuilder<'_>,
    model: Hash64,
    artifact: Hash64,
) -> Result<(), PalwStateV2Error> {
    if builder.state.kernel_route.is_none() {
        return Err(PalwStateV2Error::TirRegistrationRefused("missing genesis market ledger"));
    }
    builder.state.check_admission_genesis_market(model, artifact, false)?;
    builder.write_kernel_row(
        TABLE,
        key(b'n', &model.as_bytes()),
        Some(borsh::to_vec(&MarketAmounts::at_registration()).expect("fixed market")),
    )?;
    builder.write_kernel_row(TABLE, key(b'z', &model.as_bytes()), Some(borsh::to_vec(&artifact).expect("fixed artifact")))
}

pub(super) fn apply_registration(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    object: &PalwConsensusObjectV2,
    model: Hash64,
) -> Result<(), PalwStateV2Error> {
    let refused = PalwStateV2Error::TirRegistrationRefused;
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| refused("missing common model authority"))?;
    let block =
        route.aux_row(TABLE, &key(b'o', &model.as_bytes())).ok_or_else(|| refused("registration requires a current BFT YES"))?;
    let vote = builder.state.common_admission_decision(block).ok_or_else(|| refused("missing common model decision"))?;
    let head: Option<(Hash64, u64)> = route.aux_row(TABLE, &key(b'm', &model.as_bytes()));
    let kernel = builder.extras.common_admission_kernel.ok_or_else(|| refused("inactive common admission kernel"))?;
    if !vote.yes
        || builder.state.common_admission_conflict(vote.anchor).is_some()
        || point.daa_score >= vote.proposal.deadline_exclusive
        || head != Some((vote.anchor, vote.proposal.generation))
        || builder.state.retired_artifact(vote.proposal.artifact_root)
        || !vote.proposal.matches_registration(object, kernel)
    {
        return Err(refused("registration differs from the current approved execution contract"));
    }
    if builder.extras.private_model_burns.iter().any(|control| control.receipt.class() == model && control.receipt.paused())
        || builder.state.common_model_stopped(model)
    {
        return Err(refused("model stopped at registration"));
    }
    if builder.state.moe3_market(model).is_none() {
        if builder.state.model_market(&model).is_some() {
            return Err(refused("legacy market requires reserve migration"));
        }
        if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) {
            super::moe3_migration::close_unused_whole_market(builder, point, model)?;
        }
        builder.write_kernel_row(
            TABLE,
            key(b'n', &model.as_bytes()),
            Some(borsh::to_vec(&MarketAmounts::at_registration()).expect("fixed market")),
        )?;
    }
    if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) {
        link_live_approval(builder, model, block)?;
    }
    builder.write_kernel_row(TABLE, key(b'v', &model.as_bytes()), Some(borsh::to_vec(&block).expect("decision pointer")))?;
    builder.write_kernel_row(TABLE, key(b'o', &model.as_bytes()), None)
}

pub(super) fn record_opening(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    p: &AdmissionProposal,
) -> Result<(), PalwStateV2Error> {
    if builder.extras.model_review_limit_daa.is_some() {
        let frozen = builder.state.mad2_admission_authority().ok_or(PalwStateV2Error::DeltaMismatch("missing opening authority"))?;
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(FROZEN_AUTHORITY, point.block), Some(&frozen))?;
    }
    builder.write_kernel_row(TABLE, key(b'l', &p.proposal_id.as_bytes()), Some(borsh::to_vec(&point.block).expect("fixed block")))?;
    builder.write_kernel_row(
        TABLE,
        key(b'm', &p.model.as_bytes()),
        Some(borsh::to_vec(&(point.block, p.generation)).expect("fixed generation")),
    )?;
    builder.write_kernel_row(TABLE, key(b'j', &point.block.as_bytes()), Some(borsh::to_vec(&p).expect("bounded proposal")))
}

pub(super) fn record_decision(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    vote: &AdmissionDecision,
) -> Result<(), PalwStateV2Error> {
    if builder.state.common_admission_pending(vote.anchor, point.daa_score) != Some(vote.proposal) {
        return Err(PalwStateV2Error::DeltaMismatch("common ballot opening changed"));
    }
    let current = builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut);
    if current {
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(FIRST_DECISION, vote.anchor), Some(&point.block))?;
    }
    builder.write_kernel_row(TABLE, key(b'j', &vote.anchor.as_bytes()), None)?;
    let model = vote.proposal.model;
    let hex64_opening = builder.state.registered_hex64_opening_matches(model, vote.anchor);
    if hex64_opening {
        builder.write_kernel_row(TABLE, retirement_key(REGISTERED_HEX64_OPENING, model), None)?;
    }
    if vote.yes && !builder.state.retired_artifact(vote.proposal.artifact_root) && !builder.state.common_model_stopped(vote.proposal.model) {
        let registered = builder.state.class(&model).is_some_and(|r| r.artifact_root == vote.proposal.artifact_root)
            && builder.state.tir_class_v1(&model).is_some();
        if current && hex64_opening && registered && builder.state.moe3_market(model).is_none() {
            // This class is already registered. Only an empty legacy market can be closed
            // here; a funded legacy market requires its own authenticated migration.
            super::moe3_migration::close_unused_whole_market(builder, point, model)?;
            builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &model.as_bytes()), Some(&MarketAmounts::at_registration()))?;
        }
        // Reapproval on an already initialized market leaves inventory, balances,
        // and the original registration intact. A NO never consumes a live approval.
        let existing = registered && builder.state.moe3_market(model).is_some();
        if current && existing {
            link_live_approval(builder, model, point.block)?;
        }
        let pointer = if existing { b'v' } else { b'o' };
        builder.write_kernel_row(
            TABLE,
            key(pointer, &model.as_bytes()),
            Some(borsh::to_vec(&point.block).expect("decision pointer")),
        )?;
    }
    builder.write_kernel_row(TABLE, key(b'k', &point.block.as_bytes()), Some(borsh::to_vec(&vote).expect("bounded ballot")))
}

/// Keep the current eligible approval separate from the historical registration
/// pointer. Removing a conflicted generation must leave unrelated approvals live.
/// Each update touches only the two adjacent YES decisions for that model.
pub(super) fn link_live_approval(builder: &mut TransitionBuilder<'_>, model: Hash64, block: Hash64) -> Result<(), PalwStateV2Error> {
    let prior = builder.state.live_admission_block(model);
    if prior == Some(block) { return Ok(()); }
    if let Some(prior) = prior {
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(NEXT_YES, prior), Some(&block))?;
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(PRIOR_YES, block), Some(&prior))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(LIVE_HEAD, model), Some(&Some(block)))
}

pub(super) fn record_conflict(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, opposite: &AdmissionDecision,
) -> Result<(), PalwStateV2Error> {
    let invalid = PalwStateV2Error::DeltaMismatch("opposing quorum differs from the retained MAD2 decision");
    let (first_block, first) = builder.state.first_admission_decision(opposite.anchor).ok_or(invalid)?;
    if first.anchor != opposite.anchor || first.proposal != opposite.proposal || first.yes == opposite.yes
        || point.daa_score >= first.proposal.deadline_exclusive || builder.state.common_admission_conflict(first.anchor).is_some()
    {
        return Err(PalwStateV2Error::DeltaMismatch("MAD2 conflict no longer open for this proposal"));
    }
    let model = first.proposal.model;
    let heads = if first.yes { (first_block, point.block) } else { (point.block, first_block) };
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(CONFLICT, first.anchor), Some(&heads))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(b'k', &point.block.as_bytes()), Some(opposite))?;
    if !first.yes { return Ok(()); }
    let prior: Option<Hash64> = builder.state.admission_index(PRIOR_YES, first_block);
    let next: Option<Hash64> = builder.state.admission_index(NEXT_YES, first_block);
    if let Some(next) = next {
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(PRIOR_YES, next), prior.as_ref())?;
        builder.write_kernel_row(TABLE, retirement_key(NEXT_YES, first_block), None)?;
    } else if builder.state.live_admission_block(model) == Some(first_block) {
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(LIVE_HEAD, model), Some(&prior))?;
    }
    if let Some(prior) = prior {
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(NEXT_YES, prior), next.as_ref())?;
        builder.write_kernel_row(TABLE, retirement_key(PRIOR_YES, first_block), None)?;
    }
    Ok(())
}

pub(super) fn apply_review(
    builder: &mut TransitionBuilder<'_>,
    parent: Option<Hash64>,
    point: &PalwBlockContextV2,
    case: review::AuthorizedReview,
) -> Result<(), PalwStateV2Error> {
    let record = case.record(point.block);
    let terms = record.terms;
    if parent != Some(terms.parent)
        || builder.state.mad2_admission_authority() != Some(case.authority())
        || !builder.state.review_context(&terms, builder.extras.model_review_limit_daa.unwrap_or(PRIVATE_REVIEW_LIMIT)).is_some_and(|context| context.admits(terms, point.daa_score))
    {
        return Err(PalwStateV2Error::DeltaMismatch("retirement review predecessor changed"));
    }
    if builder.extras.model_review_limit_daa.is_some() {
        builder.write_kernel_row_encoded_v1(TABLE, &[DECISION_WITNESS, point.block.as_byte_slice()].concat(), Some(&case.witness))?;
    }
    if matches!(terms.action, review::Action::Reject { .. }) {
        let opening = builder.state.retirement_review(terms.model).ok_or(PalwStateV2Error::DeltaMismatch("missing review"))?;
        bmr1::review_hold::close(builder, opening)?;
    }
    if terms.action == review::Action::Open {
        let market = builder.state.moe3_market(terms.model).ok_or(PalwStateV2Error::DeltaMismatch("missing review market"))?;
        market.effective_reserve().map_err(|_| PalwStateV2Error::DeltaMismatch("invalid review market"))?;
        let lots = bmr1::review_hold::open(builder, record, point.daa_score)?;
        let assets = crate::palw_bmr1::OpeningAssets { review: record, authority: case.authority(), quorum_marker: case.marker(), lots, market };
        builder.write_kernel_row_encoded_v1(TABLE, &key(b'Z', &terms.case_id.as_bytes()), Some(&assets))?;
        builder.write_kernel_row(
            TABLE,
            key(b'y', &terms.case_id.as_bytes()),
            Some(borsh::to_vec(&point.block).expect("fixed block")),
        )?;
    }
    builder.write_kernel_row(TABLE, key(b'Y', &terms.model.as_bytes()), Some(borsh::to_vec(&record).expect("bounded review")))
}

pub(super) fn apply_retirement(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    ballot: retirement::Ballot,
    quorum: [u8; 64],
) -> Result<(), PalwStateV2Error> {
    let invalid = || PalwStateV2Error::DeltaMismatch("BMR1 signed retirement cut changed");
    let review = parent.bmr1_review_collateral(ballot.case_id, point.daa_score)?.ok_or_else(invalid)?;
    if retirement::Ballot::from_review(ballot.genesis, &review) != Some(ballot)
        || builder.state.moe3_market(ballot.model) != Some(ballot.market)
        || builder.state.retired_artifact(ballot.artifact)
    {
        return Err(invalid());
    }
    let record = retirement::Record { ballot, quorum, block: point.block, daa: point.daa_score };
    record.burned_misaka_sompi().ok_or(PalwStateV2Error::Overflow("BMR1 total burned MISAKA"))?;
    let opening = review.opening.review;
    bmr1::cancel_receipts(builder, opening, ballot.receipts, point.daa_score)?;
    bmr1::review_hold::burn_lots(builder, opening, ballot.lots)?;
    builder.write_kernel_row(TABLE, key(b'n', &ballot.model.as_bytes()), None)?;
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(b"BMR1/retired-model/", ballot.model), Some(&record))?;
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(b"BMR1/retired-root/", ballot.artifact), Some(&ballot.model))
}

pub(super) fn apply_safety(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    control: &mad2_admission::control::Control,
) -> Result<(), PalwStateV2Error> {
    let count = builder.state.safety_next(control).ok_or(PalwStateV2Error::DeltaMismatch("model safety predecessor changed"))?;
    let (stop, active) = match control.action {
        mad2_admission::control::Action::Stop { .. } => (point.block, true),
        mad2_admission::control::Action::Release { stop } => (stop, false),
    };
    builder.write_kernel_row(
        TABLE,
        key(b't', &stop.as_bytes()),
        Some(borsh::to_vec(&(control.model, active)).expect("fixed stop")),
    )?;
    builder.write_kernel_row(
        TABLE,
        key(b's', &control.model.as_bytes()),
        Some(borsh::to_vec(&(point.block, control.sequence, count)).expect("fixed safety head")),
    )
}
