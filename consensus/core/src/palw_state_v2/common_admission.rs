//! Selected-branch RFC-0007 opening, decision and registration rows.
pub(super) mod retired_index;
use super::qf1_terminal_court::{TABLE, key};
use super::*;
use crate::palw_model_market_v1::moe3::MarketAmounts;
use crate::palw_tb1::mad2_admission::{self, AdmissionDecision, AdmissionProposal};

use crate::palw_tb1::mad2_admission::{retirement, review};

mod model_history;
mod market_origin;

// Separate selected-state attribution from the legacy collateral owner.
// The immutable original decision is retained even across reapprovals.
const HF_PENDING: &[u8] = b"\xFE/MAD2/hf-pending/v1/";
type PendingHf = (Hash64, Option<u64>, Vec<u8>);
type HfOrigin = (Hash64, Hash64, Vec<u8>, mad2_admission::identity::Source, Hash64);
const HF_FEE: &[u8] = b"\xFE/MAD2/market-fee/v1/";
type Grant = mad2_admission::identity::Grant;
/// Outer None means no HF contract. Some(None) is an explicit decision to
/// burn the entire fee. A lost or orphaned contract never changes the rate.
pub(super) fn hf_fee(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, model: Hash64,
) -> Result<Option<Option<Grant>>, PalwStateV2Error> {
    let origin = route.aux.contains_key(&(TABLE, retirement_key(REGISTRANT_ID, model)));
    match (origin, route.aux.get(&(TABLE, retirement_key(HF_FEE, model)))) {
        (false, None) => Ok(None),
        (true, Some(bytes)) => {
            let grant: Option<Grant> = borsh::from_slice(bytes).map_err(|_| PalwStateV2Error::DeltaMismatch("invalid developer pin"))?;
            if grant.is_some_and(|g| !g.valid()) || route.aux.contains_key(&(TABLE, key(b'z', model.as_byte_slice()))) {
                return Err(PalwStateV2Error::DeltaMismatch("invalid HF market origin"));
            }
            Ok(Some(grant))
        }
        _ => Err(PalwStateV2Error::DeltaMismatch("missing or orphaned HF market terms")),
    }
}
const REGISTRANT_ID: &[u8] = b"\xFE/MAD2/registrant/v1/";
impl PalwChainStateV2 {
    pub fn model_registration_key(&self, model: Hash64) -> Option<Vec<u8>> {
        self.hf_proposal_origin(model).map(|(key, _)| key)
    }

    /// Selected original proposer and pinned source, including after a reapproval.
    /// Neither the proposer key nor the URL alone authorizes a fee payment.
    pub fn hf_proposal_origin(&self, model: Hash64) -> Option<(Vec<u8>, mad2_admission::identity::Source)> {
        let (block, reference, key, source, terms): HfOrigin = self.admission_index(REGISTRANT_ID, model)?;
        if !mad2_admission::identity::valid_source(&source) { return None; }
        let class = self.class(&model)?;
        let vote = self.common_admission_decision(block)?;
        let grant = hf_fee(self.kernel_route.as_ref()?, model).ok()??;
        let base = mad2_admission::identity::commitment(&vote.proposal, &source);
        (class.registrant_bond.is_none() && class.registered_daa > 0 && vote.yes && vote.proposal.model == model
            && vote.proposal.artifact_root == class.artifact_root && vote.proposal.registration_ref == reference
            && grant.map_or(base, |g| g.bind(base)) == terms
            && key.len() == 2592 && key.iter().any(|b| *b != 0)).then_some((key, source))
    }

    pub(super) fn check_hf_market_history(&self, enabled: bool) -> std::io::Result<()> {
        let Some(r) = self.kernel_route.as_ref() else { return Ok(()) };
        for prefix in [REGISTRANT_ID, HF_FEE] {
            for ((_, key), _) in r.aux.range((TABLE, prefix.to_vec())..)
                .take_while(|((table, k), _)| *table == TABLE && k.starts_with(prefix))
            {
                if !enabled || key.len() != prefix.len() + 64
                    || self.hf_market_fee(Hash64::from_slice(&key[prefix.len()..])).is_none()
                {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "missing or conflicting HF opening decision"));
                }
            }
        }
        Ok(())
    }

    pub fn hf_market_fee(&self, model: Hash64) -> Option<Option<Grant>> {
        self.hf_proposal_origin(model)?;
        hf_fee(self.kernel_route.as_ref()?, model).ok()?
    }

    // Missing or corrupt decision history must not turn a signed
    // registration into a genesis class. Check raw provenance first.
    pub(crate) fn has_registration_identity_row(&self, model: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route|
            route.aux.contains_key(&(TABLE, [REGISTRANT_ID, model.as_byte_slice()].concat())))
    }

    pub(crate) fn has_registration_origin(&self, model: Hash64) -> bool {
        self.class(&model).is_some_and(|row| row.registrant_bond.is_some()) || self.model_registration_key(model).is_some()
    }
}

// Bound for the isolated MAD2CM1 profile, in DAA units.
const PRIVATE_REVIEW_LIMIT: u64 = 64;

// The private roster, proposal and ballot variants predate common admission.
// Reject them at both restricted folds, independent of any fixture flags.
fn outside_restricted_authority(update: &Qf1TerminalUpdate) -> bool {
    use mad2_admission::control::Action;
    match update {
        Qf1TerminalUpdate::ModelRotation(_) | Qf1TerminalUpdate::Moe3ServicePlan(_)
        | Qf1TerminalUpdate::AdmissionAuthority(_) | Qf1TerminalUpdate::AdmissionOpening(_)
        | Qf1TerminalUpdate::AdmissionBallot { .. } => true,
        Qf1TerminalUpdate::ModelSafety(control) => !matches!(control.control.action, Action::Stop { .. }),
        _ => false,
    }
}

pub(super) fn check_autonomous_authority(update: Option<&Qf1TerminalUpdate>) -> Result<(), PalwStateV2Error> {
    let denied = match update {
        Some(Qf1TerminalUpdate::RetirementReview(_) | Qf1TerminalUpdate::ModelRetirement(_)) => true,
        // Markets come from the authenticated genesis list. Enrolling the
        // committee later must never install a model or skip owner funding.
        Some(Qf1TerminalUpdate::CommonAuthority { funded, genesis_models, .. }) => funded.is_none() || !genesis_models.is_empty(),
        _ => update.is_some_and(outside_restricted_authority),
    };
    if denied {
        return Err(PalwStateV2Error::DeltaMismatch("decision outside autonomous model authority"));
    }
    Ok(())
}

// New reviews cannot open at/after the cut. A rejection or certificate
// still requires the exact selected pre-cut opening, collateral, original
// authority, deadline and quorum. No migration-generated votes or releases.
pub(super) fn check_migrated_authority(update: Option<&Qf1TerminalUpdate>) -> Result<(), PalwStateV2Error> {
    let denied = match update {
        Some(Qf1TerminalUpdate::CommonAuthority { .. }) => true,
        Some(Qf1TerminalUpdate::RetirementReview(case)) => case.opening_model().is_some(),
        _ => update.is_some_and(outside_restricted_authority),
    };
    if denied {
        return Err(PalwStateV2Error::DeltaMismatch("decision outside migrated T12 model authority"));
    }
    Ok(())
}

fn review_limit(policy: Option<crate::palw_bmr1_consent::Policy>, governance_limit: Option<u64>) -> u64 {
    match (policy, governance_limit) {
        (Some(policy), Some(limit)) => policy.max_review_daa.min(limit),
        (Some(policy), None) => policy.max_review_daa,
        (None, limit) => limit.unwrap_or(PRIVATE_REVIEW_LIMIT),
    }
}

fn retirement_key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

// Selected-chain indices for decisions made under the current cut. The immutable
// decision row is retained for historical claims and opposing-quorum evidence.
pub(super) const REGISTERED_HEX64_OPENING: &[u8] = b"MAD2/registered-hex64-opening/";
pub(super) const EVIDENCE_END: &[u8] = b"MAD2/evidence-end/";
pub(super) const TIMELY: &[u8] = b"MAD2/timely/";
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
        self.kernel_route.as_ref()?.aux_row(TABLE, &retirement_key(retired_index::MODEL, model))
    }

    pub fn retired_artifact(&self, root: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, retirement_key(retired_index::ARTIFACT, root))))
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
        let receipts = self.collect_bmr1_receipt_scope(terms.model, bmr1::qf1::review_limit(self, case_id)?, Some(&mut receipt_cancellations))?;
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
        self.bmr1_retirement(model).is_none() && self.model_authorized_at_cut(model, daa, cut) && !self.retirement_review(model).is_some_and(|r| r.active(daa))
    }

    /// Technical part of RFC-0005 §10, for new paid inputs only. A vote
    /// persists across committee outages, but cannot enable an unknown
    /// primitive set or a different version of the selected TIR rules.
    pub(crate) fn paid_kernel_matches(
        &self, params: &crate::config::params::Params, model: Hash64, daa: u64, kernel: Hash64,
    ) -> bool {
        let Some(record) = self.tir_class_v1(&model) else { return false };
        record.facts.class_id == model
            && params.palw_tir_v1_fence().is_some_and(|f| f.prim_set_id == record.prim_set_id)
            && mad2_admission::registration::active_kernel(params, daa) == Some(kernel)
    }

    /// Scope the check to a new Job or EXEC. A retained obligation is
    /// reopened against its original profile, even after a stop or change.
    /// A selected (decision or genesis work ID, descriptor) is a read-only
    /// input check. It does not attest funding, job capacity or authorization to sign.
    pub fn paid_model_input_at(
        &self, params: &crate::config::params::Params, model: Hash64, daa: u64,
    ) -> std::io::Result<Option<(Hash64, Hash64)>> {
        let cut = params.palw_current_protocol_cut();
        if !self.model_mining_authorized_at_cut(model, daa, cut) || self.moe3_market(model).is_none() {
            return Ok(None);
        }
        if let Some(row) = params.isolated_genesis_model(model) {
            let valid = daa >= row.from && self.genesis_market_matches(model, row.artifact)
                && self.effective_admission_receipt_at_cut(model, daa, cut).is_none()
                && self.common_admission_decision(row.accepted).is_none()
                && mad2_admission::registration::registered_hex64_active(params, daa)
                && mad2_admission::registration::active_kernel(params, daa)
                    .is_some_and(|kernel| self.paid_kernel_matches(params, model, daa, kernel))
                && crate::palw_tir_container_v1::palw_tir_bound_container_v1(self, model)
                    .is_some_and(|c| c.bound_daa <= daa && (!params.prebound_paid_fleet() || c.bound_daa == 0)
                        && c.container_root == row.container && c.inner_leaf_count == row.leaves);
            return Ok(valid.then_some((row.accepted, row.descriptor)));
        }
        if let Some(row) = self.genesis_work(model)? {
            let id = row.id();
            let valid = row.bound_at(self, daa) && params.resident_service_v3_active_at(daa)
                && self.common_admission_decision(id).is_none()
                && self.paid_kernel_matches(params, model, daa, row.model.kernel_contract)
                && params.palw_genesis_work_v1.as_ref().is_some_and(|rows| {
                    rows.binary_search_by_key(&model, |entry| entry.model.model).is_ok_and(|i| rows[i] == row)
                });
            return Ok(valid.then_some((id, row.model.descriptor)));
        }
        let Some((block, vote)) = self.effective_admission_receipt_at_cut(model, daa, cut) else { return Ok(None) };
        Ok(self.paid_decision_matches(params, model, daa, block, &vote).then_some((block, vote.proposal.descriptor)))
    }

    /// The caller resolves the effective receipt at this exact selected point.
    pub(crate) fn paid_decision_matches(
        &self, params: &crate::config::params::Params, model: Hash64, daa: u64, block: Hash64, vote: &AdmissionDecision,
    ) -> bool {
        let p = vote.proposal;
        let anchor = self.kernel_route.as_ref()
            .and_then(|route| route.aux_row::<Hash64>(TABLE, &key(b'l', &p.proposal_id.as_bytes())));
        // Pre-cut decisions did not index opposing ballots. A fresh
        // autonomous chain records the primary decision from the outset.
        let primary = !params.autonomous_model_governance_at(daa)
            || self.admission_index::<Hash64>(FIRST_DECISION, vote.anchor) == Some(block);
        primary && anchor == Some(vote.anchor)
            && (!params.bondless_model_registration() || self.model_registration_key(model).is_some())
            && vote.yes && p.model == model && p.generation != 0
            && self.class(&model).is_some_and(|class| class.artifact_root == p.artifact_root)
            && self.common_admission_conflict(vote.anchor).is_none()
            && self.paid_kernel_matches(params, model, daa, p.kernel_contract)
    }

    /// A worker may wait for another selected point under the same signed registration.
    /// This neither authorizes work nor extends the intake window. Recheck all admission
    /// conditions (including the producer bond) against the new candidate before mining.
    pub fn model_mining_temporarily_paused_at_cut(
        &self, model: Hash64, artifact: Hash64, accepted: Hash64, descriptor: Hash64, daa: u64, cut: Option<u64>,
    ) -> bool {
        if !cut.is_some_and(|at| daa >= at)
            || !self.class(&model).is_some_and(|row| row.artifact_root == artifact && matches!(row.status, PalwClassStatusV2::Active))
            || self.bmr1_retirement(model).is_some()
            || self.retired_artifact(artifact)
            || self.model_line(&model).is_some_and(|line| line.retired_daa.is_some())
            || self.model_mining_authorized_at_cut(model, daa, cut)
        {
            return false;
        }
        match self.genesis_work_for_intake(model, accepted, descriptor, daa) {
            Err(_) => return false,
            Ok(Some(row)) if row.model.artifact != artifact => return false,
            Ok(Some(_)) => {}
            Ok(None) => {
                let Some((block, vote)) = self.effective_admission_receipt_at_cut(model, daa, cut) else { return false };
                if block != accepted || !vote.yes || vote.proposal.model != model || vote.proposal.artifact_root != artifact
                    || vote.proposal.descriptor != descriptor || self.common_admission_conflict(vote.anchor).is_some()
                {
                    return false;
                }
            }
        }
        let Ok(safety) = self.selected_safety_head(model) else { return false };
        safety.is_some_and(|(_, _, count)| count > 0)
            || self.model_burn_receipt(model).is_some_and(|r| r.class() == model && r.paused())
            || self.retirement_review(model).is_some_and(|r| r.terms.model == model && r.terms.artifact == artifact && r.active(daa))
    }

    /// Resolve the immutable registration and active execution contract on this branch.
    /// The profile binds the full ruleset, including its activation schedule.
    pub fn model_safety_scope(&self, model: Hash64, params: &crate::config::params::Params, daa: u64) -> Option<(Hash64, Hash64)> {
        use sha3::{Digest, Sha3_512};
        let rules = params.consensus_params_id_at_role_cut(daa);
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
        let profile = self.model_governance_profile_at(params, point.daa_score)?;
        if params.restricted_model_authority_at(point.daa_score)
            && !matches!(control.action, mad2_admission::control::Action::Stop { .. }) { return None; }
        if authority.policy != control.policy || control.version != authority.version || point.block != control.parent
            || point.daa_score >= control.deadline || control.deadline > profile.service_until_exclusive { return None; }
        self.safety_next(control)?;
        self.model_safety_scope(control.model, params, point.daa_score)
    }

    /// Read the same predecessor row as safety_next. Never guess the sequence after a release.
    pub fn model_safety_predecessor(&self, model: Hash64) -> Option<(Option<Hash64>, u64)> {
        self.kernel_route.as_ref()?;
        let head = self.selected_safety_head(model).ok()?;
        Some((head.map(|h| h.0), head.map_or(0, |h| h.1).checked_add(1)?))
    }

    fn safety_next(&self, control: &mad2_admission::control::Control) -> Option<u64> {
        let model = control.model;
        if self.class(&model)?.artifact_root != control.artifact {
            return None;
        }
        let route = self.kernel_route.as_ref()?;
        let head = self.selected_safety_head(model).ok()?;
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
        let Ok(safety) = self.selected_safety_head(model) else { return true };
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

    /// W15 restore validation. Genesis membership comes from the supplied
    /// network inventory. Every other TIR row must retain its original YES.
    pub(super) fn check_initial_paid_history(&self, catalog: &[(Hash64, Hash64)]) -> std::io::Result<()> {
        let invalid = || std::io::Error::other("missing or inconsistent W15 registration history");
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        for &(model, root) in catalog {
            if !self.genesis_market_matches(model, root) || self.tir_class_v1(&model).is_none()
                || self.has_registration_identity_row(model)
                || route.aux.contains_key(&(TABLE, key(b'v', model.as_byte_slice())))
                || (self.moe3_market(model).is_none() && self.bmr1_retirement(model).is_none())
            {
                return Err(invalid());
            }
        }
        for (model, class) in self.classes_iter() {
            if self.tir_class_v1(model).is_some() && !catalog.contains(&(*model, class.artifact_root))
                && (self.model_registration_key(*model).is_none()
                    || route.aux.contains_key(&(TABLE, key(b'z', model.as_byte_slice())))
                    || !route.aux.contains_key(&(TABLE, key(b'v', model.as_byte_slice()))))
            {
                return Err(invalid());
            }
        }
        for ((table, k), _) in route.aux.range((TABLE, REGISTRANT_ID.to_vec())..) {
            if *table != TABLE || !k.starts_with(REGISTRANT_ID) { break; }
            let id = Hash64::from_bytes(k[REGISTRANT_ID.len()..].try_into().map_err(|_| invalid())?);
            if self.tir_class_v1(&id).is_none() || self.model_registration_key(id).is_none() {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub fn genesis_market_matches(&self, model: Hash64, artifact: Hash64) -> bool {
        let genesis: Option<Hash64> = self.kernel_route.as_ref().and_then(|route| route.aux_row(TABLE, &key(b'z', &model.as_bytes())));
        genesis == Some(artifact) && self.class(&model).is_some_and(|r|
            r.registered_daa == 0 && r.registrant_bond.is_none() && r.artifact_root == artifact)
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
        if genesis.is_some_and(|root| self.class(&model).is_some_and(|r| r.artifact_root == root))
            && !self.has_registration_identity_row(model)
        {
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
        let route = self.kernel_route.as_ref()?;
        match route.aux.get(&(TABLE, retirement_key(LIVE_HEAD, model))) {
            Some(raw) => borsh::from_slice::<Option<Hash64>>(raw).ok().flatten(),
            None => route.aux_row(TABLE, &key(b'v', &model.as_bytes())),
        }
    }

    pub fn effective_admission_at_cut(&self, model: Hash64, daa: u64, cut: Option<u64>) -> Option<AdmissionDecision> {
        self.effective_admission_receipt_at_cut(model, daa, cut).map(|(_, decision)| decision)
    }

    pub fn effective_admission_receipt_at_cut(&self, model: Hash64, daa: u64, cut: Option<u64>) -> Option<(Hash64, AdmissionDecision)> {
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

    /// Observe exactly this retained decision. The current enrollment and
    /// the number of RPC readers say nothing about the original electorate.
    pub fn mad2_retained_quorum(&self, params: &crate::config::params::Params, block: Hash64) -> Option<serde_json::Value> {
        let vote = self.common_admission_decision(block)?;
        let authority = self.frozen_admission_authority(vote.anchor)?;
        let witness: Vec<u8> = self.admission_index(DECISION_WITNESS, block)?;
        let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let (seats, required, signed) = mad2_admission::retained_quorum_counts(&witness, network.as_bytes(), authority, vote)?;
        Some(serde_json::json!({
            "decision":block, "anchor":vote.anchor, "yes":vote.yes, "authority":authority.block,
            "marker":Hash64::from_bytes(vote.marker), "rosterMarker":Hash64::from_bytes(authority.marker),
            "seats":seats, "required":required, "signed":signed
        }))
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
            operator, bond, deadline_exclusive: proposal.deadline_exclusive, yes_signature: self.member_signature(anchor, slot, true), no_signature: self.member_signature(anchor, slot, false),
        };
        let (yes, no) = if let Some((yes, no)) = self.common_admission_conflict(anchor) {
            (Some(yes), Some(no))
        } else {
            (first.filter(|(_, v)| v.yes).map(|(b, _)| b), first.filter(|(_, v)| !v.yes).map(|(b, _)| b))
        };
        if let (Some(left), Some(right)) = (yes, no) && left == right {
            use crate::palw_tb1::mad2_quorum::Witness;
            let pair = self.mad2_opposing_evidence(left)?;
            let (size, body) = pair.strip_prefix(mad2_admission::EVIDENCE_TAG)?.split_first_chunk()?;
            let (positive, negative) = body.split_at_checked(u32::from_be_bytes(*size) as usize)?;
            if let Some(signature) = Witness::decode(positive)?.signature_for_slot(slot) { duty.yes_signature = Some(signature.to_vec()); }
            if let Some(signature) = Witness::decode(negative)?.signature_for_slot(slot) { duty.no_signature = Some(signature.to_vec()); }
            return Some(duty);
        }
        for (block, output) in [(yes, &mut duty.yes_signature), (no, &mut duty.no_signature)] {
            if let Some(block) = block {
                let witness: Vec<u8> = self.admission_index(DECISION_WITNESS, block)?;
                if let Some(signature) = crate::palw_tb1::mad2_quorum::Witness::decode(&witness)?.signature_for_slot(slot) { *output = Some(signature.to_vec()); }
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
        (head == anchor && generation == p.generation && daa < p.deadline_exclusive
            && self.common_admission_conflict(anchor).is_none()).then_some(p)
    }

    // A checkpoint at the end of a block can still contain the plan
    // whose stop or conflicting decision was just accepted. Reopen the
    // original proposal independently of the next tick's liveness test.
    fn first_exec_proposal(&self, model: Hash64, anchor: Hash64) -> Option<(AdmissionProposal, Option<Hash64>)> {
        let route = self.kernel_route.as_ref()?;
        let pending = route.aux.get(&(TABLE, key(b'j', &anchor.as_bytes())));
        let decision = route.aux.get(&(TABLE, retirement_key(FIRST_DECISION, anchor)));
        let (proposal, registration) = match (pending, decision) {
            (Some(raw), None) => (borsh::from_slice::<AdmissionProposal>(raw).ok()?, None),
            (None, Some(_)) => {
                let (block, vote) = self.first_admission_decision(anchor)?;
                if !vote.yes || vote.anchor != anchor { return None; }
                (vote.proposal, Some(block))
            }
            _ => return None,
        };
        if proposal.model != model || proposal.generation != 1
            || route.aux_row::<Hash64>(TABLE, &key(b'l', &proposal.proposal_id.as_bytes())) != Some(anchor)
        {
            return None;
        }
        Some((proposal, registration))
    }

    pub(crate) fn first_exec_proposal_deadline(&self, model: Hash64, anchor: Hash64, now: u64) -> Option<u64> {
        let (proposal, _) = self.first_exec_proposal(model, anchor)?;
        (now < proposal.deadline_exclusive).then_some(proposal.deadline_exclusive)
    }

    /// A plan follows the selected first proposal, never the current committee.
    /// A YES consumes the pending row. Only its unconsumed registration pointer
    /// may keep that same plan alive, and only until the original deadline.
    pub(crate) fn first_exec_plan_live(&self, model: Hash64, anchor: Hash64, now: u64) -> bool {
        let Some(route) = self.kernel_route.as_ref() else { return false };
        let head: Option<(Hash64, u64)> = route.aux_row(TABLE, &key(b'm', &model.as_bytes()));
        if head != Some((anchor, 1)) || self.common_admission_conflict(anchor).is_some()
            || self.first_lead_market_position(model).is_some() || self.moe3_market(model).is_some()
            || self.legacy_market_closed_for_new_order(model) || self.model_market(&model).is_some()
            || self.common_model_stopped(model) || self.retirement_review(model).is_some_and(|case| case.active(now))
        {
            return false;
        }
        let Some((proposal, registration)) = self.first_exec_proposal(model, anchor) else { return false };
        if now >= proposal.deadline_exclusive || self.retired_artifact(proposal.artifact_root)
            || registration.is_some_and(|block| route.aux_row::<Hash64>(TABLE, &key(b'o', &model.as_bytes())) != Some(block))
        {
            return false;
        }
        // Existing HEX64 classes may open their first atom market directly.
        // A whole-market migration and an ordinary re-registration cannot.
        match self.class(&model) {
            Some(class) => self.registered_hex64_opening_matches(model, anchor)
                && class.artifact_root == proposal.artifact_root && self.tir_class_v1(&model).is_some()
                && self.check_registered_hex64_market(model).is_ok() && !self.registered_market_requires_migration(model),
            None => !self.registered_hex64_opening_matches(model, anchor),
        }
    }

    // YES consumes the ballot row, not the registration window. Replacing
    // the model head would invalidate apply_registration and release any
    // first-EXEC plan prematurely, even when there was no budget at opening.
    fn check_registration_wait(&self, model: Hash64, daa: u64) -> Result<(), &'static str> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(()) };
        let Some(raw) = route.aux.get(&(TABLE, key(b'o', &model.as_bytes()))) else {
            // A missing pointer cannot turn a retained YES for a not-yet
            // registered class into permission to overwrite the proposal.
            if self.class(&model).is_none()
                && let Some((anchor, generation)) = route.aux_row::<(Hash64, u64)>(TABLE, &key(b'm', &model.as_bytes()))
                && let Some((_, vote)) = self.first_admission_decision(anchor)
                && vote.yes && vote.anchor == anchor && vote.proposal.model == model && vote.proposal.generation == generation
                && daa < vote.proposal.deadline_exclusive && self.common_admission_conflict(anchor).is_none()
            {
                return Err("missing registration pointer for an outstanding YES");
            }
            return Ok(());
        };
        let block = borsh::from_slice::<Hash64>(raw).map_err(|_| "invalid model registration pointer")?;
        let vote = self.common_admission_decision(block).ok_or("missing model registration decision")?;
        if !vote.yes || vote.proposal.model != model {
            return Err("model registration pointer does not name its YES");
        }
        let head: (Hash64, u64) = route.aux_row(TABLE, &key(b'm', &model.as_bytes())).ok_or("missing model proposal head")?;
        if head == (vote.anchor, vote.proposal.generation) && daa < vote.proposal.deadline_exclusive
            && self.common_admission_conflict(vote.anchor).is_none()
        {
            return Err("model YES is still awaiting registration under its original deadline");
        }
        Ok(())
    }

    /// RFC-0007: shared preflight for an addition proposal or a new YES.
    /// A pending request cannot replace the selected authorization, even with
    /// a different descriptor. Keep this out of replay, NO and evidence paths.
    /// Success here grants no right to mine or to sign.
    pub fn preflight_model_addition(
        &self, params: &crate::config::params::Params, model: Hash64, daa: u64,
    ) -> Result<(), &'static str> {
        if params.bondless_model_registration() && params.isolated_genesis_model(model).is_some() {
            return Err("fixed W15 genesis models cannot be submitted for an addition vote");
        }
        let autonomous = params.autonomous_model_governance_at(daa);
        if params.t13_market_1_at(daa) && self.moe3_market(model).is_none() {
            let schedule = params.palw_exec_schedule.as_ref().ok_or("missing listing service schedule")?;
            if !super::moe3_order::batch::venue::supply::market_room_for(self, schedule,
                params.palw_tb1_carriage.filter(|r| r.market_custody()).map(|r| r.id()))
                .map_err(|_| "listing service history unavailable")? {
                return Err("no independent listing service capacity");
            }
        }
        if autonomous || params.first_exec_schedule().is_some_and(|s| s.active_at(daa)) {
            self.check_registration_wait(model, daa)?;
        }
        if !autonomous { return Ok(()); }
        self.check_new_model_addition(model, daa, params.palw_current_protocol_cut())
    }

    fn check_new_model_addition(&self, model: Hash64, daa: u64, cut: Option<u64>) -> Result<(), &'static str> {
        if self.common_model_stopped(model) {
            return Err("model addition cannot override a selected stop or retirement");
        }
        if self.model_authorized_at_cut(model, daa, cut) {
            return Err("existing model authorization cannot be replaced by a new addition vote");
        }
        if self.moe3_legacy_market_pending(model) {
            return Err("model addition cannot replace an unfinished market migration");
        }
        Ok(())
    }

    /// Generation permitted by the selected branch when opening a new model proposal.
    pub fn next_admission_generation(&self, model: Hash64, daa: u64) -> Option<u64> {
        let route = self.kernel_route.as_ref()?;
        let head = route.aux.get(&(TABLE, key(b'm', &model.as_bytes())))
            .map(|raw| borsh::from_slice::<(Hash64, u64)>(raw)).transpose().ok()?;
        match head {
            Some((anchor, generation)) if self.common_admission_pending(anchor, daa).is_none() => generation.checked_add(1),
            Some(_) => None,
            None => Some(1),
        }
    }

    fn opening_matches_selected_history(&self, p: &AdmissionProposal, daa: u64) -> bool {
        let Some(route) = self.kernel_route.as_ref() else { return false };
        daa < p.deadline_exclusive
            && !route.aux.contains_key(&(TABLE, key(b'l', &p.proposal_id.as_bytes())))
            && !self.retired_artifact(p.artifact_root)
            && self.bmr1_retirement(p.model).is_none()
            && self.next_admission_generation(p.model, daa) == Some(p.generation)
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
        crate::palw_tb1::candidate_carriage::transition_tag_for_profile(txs, true, true, false, params.public_model_profile_at(daa).is_some()).ok()??;
        let authority = self.mad2_admission_authority()?;
        let policy = params.palw_bmr1_policy.filter(|p| daa >= p.from_daa);
        let parent = self.last_point()?.block;
        let profile = if params.public_model_profile_at(daa).is_some() { Some(self.model_governance_profile_at(params, daa)?) } else { None };
        if profile.is_some() {
            if let Some(update) = self.model_evidence_update(txs, network, daa) { return Some(update); }
        }
        if profile.is_some_and(|p| daa >= p.service_until_exclusive)
            && mad2_admission::carrier(txs, mad2_admission::QUORUM_TAG).is_none()
            && !matches!(review::carrier_terms(txs).map(|t| t.action), Some(review::Action::Reject { .. })) { return None; }
        if !params.restricted_model_authority_at(daa) && profile.is_none_or(|p| p.service_grant)
            && let Some((authorization, marker)) = (match policy {
                Some(p) => crate::palw_bmr1_service::verify_authorized(txs, network, authority, parent, daa, p),
                None => mad2_admission::service::Plan::verify(txs, network, authority, parent, daa),
            }) {
            let plan = &authorization.plan;
            let (start, length) = policy.map_or((0, mad2_admission::service::PERIOD_DAA), |p| (p.from_daa, p.service_period_daa));
            if profile.is_some_and(|p| plan.period.checked_add(1).and_then(|n| n.checked_mul(length)).and_then(|n| start.checked_add(n))
                .is_none_or(|end| end > p.service_until_exclusive)) || self.read_bmr1_service_plan(policy, plan.period).ok()?.is_some() { return None; }
            if profile.is_some() && !plan.payees.iter().enumerate().all(|(slot, payee)|
                u32::try_from(slot).ok().and_then(|slot| self.mad2_service_seat(authority.block, slot))
                    .and_then(|(_, bond, _, _)| self.bond(&bond)).is_some_and(|bond| bond.payout_payload == *payee))
            { return None; }
            return Some((marker, Qf1TerminalUpdate::Moe3ServicePlan(authorization)));
        }
        let review_authority = match review::carrier_terms(txs) {
            Some(review::Terms { action: review::Action::Reject { .. }, case_id, .. }) => self.bmr1_opening_assets(case_id)?.authority,
            _ => authority,
        };
        if profile.is_none_or(|p| p.retirement_review_grant)
            && let Some(case) = review::verify(txs, network, review_authority, parent, daa, |terms| {
                if terms.action == review::Action::Open {
                    if params.restricted_model_authority_at(daa) { return None; }
                    if let Some(p) = policy {
                        if terms.case_id != crate::palw_bmr1_consent::public_case_id(network, p, terms) { return None; }
                    } else if profile.is_none() && !params.private_common_admission() { return None; }
                }
                self.review_context(terms, review_limit(policy, profile.map(|p| p.max_retirement_review_daa)))
            })
        {
            if profile.is_some() && case.deadline() > self.mad2_generation(review_authority.block)?.3 { return None; }
            if let Some(model) = case.opening_model() {
                let capacity = policy.map_or(bmr1::review_hold::PRIVATE_UNWIND_UNITS, |p| p.unwind_units);
                self.opening_lot_scope_with_limit(model, daa, capacity)?;
                if txs.iter().flat_map(|tx| &tx.inputs).any(|input| self.bmr1_review_targets_funding(model, input.previous_outpoint)) {
                    return None;
                }
            }
            return Some((case.marker(), Qf1TerminalUpdate::RetirementReview(Box::new(case))));
        }
        if let Some(control) =
            mad2_admission::control::verify_inner(txs, network, authority, |control| profile.map_or(authority.policy, |p| control.role_assignment(p)),
                self.last_point()?.block, daa, profile.map(|_| |control: &mad2_admission::control::Control|
                    self.model_safety_scope(control.model, params, daa)))
        {
            if params.restricted_model_authority_at(daa)
                && !matches!(control.control.action, mad2_admission::control::Action::Stop { .. }) {
                return None;
            }
            if profile.is_some_and(|p| control.control.deadline > p.service_until_exclusive) { return None; }
            self.safety_next(&control.control)?;
            return Some((control.marker, Qf1TerminalUpdate::ModelSafety(control)));
        }
        if let Some(p) = mad2_admission::opening(txs, authority, daa) {
            self.preflight_model_addition(params, p.model, daa).ok()?;
            if profile.is_some_and(|profile| p.deadline_exclusive > profile.service_until_exclusive)
                || !self.opening_matches_selected_history(&p, daa)
            {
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
        // Preserve opposite-vote evidence above, including against an already
        // effective YES. Only a new affirmative decision confers authority.
        if vote.yes {
            self.preflight_model_addition(params, vote.proposal.model, daa).ok()?;
            if params.bondless_model_registration() && self.class(&vote.proposal.model).is_none() {
                let (anchor, window, raw): PendingHf = self.admission_index(HF_PENDING, vote.proposal.model)?;
                let object = mad2_admission::registration::decode_candidate(&raw, params)?;
                if anchor != vote.anchor || !mad2_admission::identity::matches(&vote.proposal, &object)
                    || mad2_admission::registration::hf_window(params, self, &object, daa)? != window
                    || !self.canonical_registration_matches(anchor, &vote.proposal, &object, vote.proposal.kernel_contract).ok()?
                { return None; }
                let crate::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { return None };
                let families = self.chain_certified_families(PalwCertifiedLaneV1::Attempt);
                crate::palw_tir_registration_dispatch_v1::palw_tir_registration_preflight_selected_at_v1(
                    params, bundle, &object, daa, &families,
                ).ok()?;
            }
        }
        if mad2_admission::registration::active_kernel(params, daa) != Some(vote.proposal.kernel_contract) {
            return None;
        }
        Some((vote.marker, Qf1TerminalUpdate::CommonDecision(Box::new(vote))))
    }
}

impl PalwChainStateV2 {
    /// Match immutable origins at cold restore. A stopped model keeps its
    /// original market. A pending migration has no mining authorization yet.
    pub(super) fn check_genesis_market_history(
        &self, models: &[(Hash64, Hash64)], active: bool,
    ) -> std::io::Result<()> {
        self.check_autonomous_model_history(active)?;
        self.check_autonomous_market_origins(active)?;
        let mut expected = std::collections::BTreeMap::new();
        let head: Option<(Hash64, u64)> = self.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, OPENING_HEAD));
        for &(model, artifact) in models {
            let Some(class) = self.class(&model) else {
                return Err(std::io::Error::other("missing registered Genesis model"));
            };
            if class.artifact_root != artifact || class.registered_daa != 0 || class.registrant_bond.is_some() {
                return Err(std::io::Error::other("Genesis model registration changed"));
            }
            let pending = self.moe3_legacy_market_pending(model);
            let installed = self.moe3_market(model).is_some()
                || self.last_point().is_some_and(|tip| self.frozen_market(model, tip.daa_score).is_some());
            if (pending || installed) != active || !self.genesis_migration_matches(model, artifact, installed) {
                return Err(std::io::Error::other("Genesis market differs from its activation or migration"));
            }
            let position = self.first_lead_market_position(model);
            if installed != position.is_some() || position.is_some_and(|rank| head.is_none_or(|(_, last)| rank > last)) {
                return Err(std::io::Error::other("inconsistent Genesis market opening order"));
            }
            if installed {
                expected.insert(key(b'z', &model.as_bytes()), artifact);
            }
        }
        if let Some(route) = &self.kernel_route {
            for ((table, k), raw) in route.aux.range((TABLE, vec![b'z'])..) {
                if *table != TABLE || k.first() != Some(&b'z') {
                    break;
                }
                if k.len() != 65 || expected.remove(k).is_none_or(|id| raw.as_slice() != id.as_byte_slice()) {
                    return Err(std::io::Error::other("unexpected Genesis authorization or artifact"));
                }
            }
        }
        if !expected.is_empty() {
            return Err(std::io::Error::other("missing Genesis authorization"));
        }
        Ok(())
    }

    /// Validate genesis rows before funding enrollment, using the same rules as the authority fold.
    pub fn check_admission_genesis_market(&self, model: Hash64, artifact: Hash64, migrate: bool) -> Result<(), PalwStateV2Error> {
        self.require_unopened_market(model)?;
        if migrate {
            let row = self.class(&model).ok_or(PalwStateV2Error::TirRegistrationRefused("missing genesis class"))?;
            if row.artifact_root != artifact || row.registrant_bond.is_some() || self.moe3_market(model).is_some()
                || self.moe3_legacy_market_pending(model) || self.moe3_legacy_market_migrated(model)
            {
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

pub(super) const OPENING_PREFIX: &[u8] = b"FIRSTL01/market/";
pub(super) const OPENING_HEAD: &[u8] = b"FIRSTL01/head";

impl PalwChainStateV2 {
    pub(crate) fn first_lead_market_position(&self, model: Hash64) -> Option<u64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &[OPENING_PREFIX, model.as_byte_slice()].concat())
    }

    /// Read the historical effective opening, not the currently live vote.
    /// ACTIVE records either the direct YES or the later registration that
    /// installed its market. A new generation cannot impersonate the first.
    pub fn first_exec_selected_opening(&self, model: Hash64) -> Option<(u64, Hash64, Hash64, Hash64)> {
        let route = self.kernel_route.as_ref()?;
        let position = self.first_lead_market_position(model)?;
        let (head, last): (Hash64, u64) = route.aux_row(TABLE, OPENING_HEAD)?;
        let opened: Hash64 = self.admission_index(super::moe3_migration::ACTIVE, model)?;
        if position > last || (position == last) != (opened == head)
            || self.model_market(&model).is_some() || self.moe3_legacy_market_pending(model)
            || route.aux.contains_key(&(TABLE, retirement_key(super::moe3_migration::HISTORICAL, model)))
            || route.aux.contains_key(&(TABLE, key(b'z', &model.as_bytes())))
        {
            return None;
        }
        self.moe3_market(model)?.effective_reserve().ok()?;
        let decision = if self.common_admission_decision(opened).is_some_and(|v| v.proposal.model == model) {
            opened
        } else {
            route.aux_row(TABLE, &key(b'v', &model.as_bytes()))?
        };
        let vote = self.common_admission_decision(decision)?;
        let class = self.class(&model)?;
        if !vote.yes || self.first_exec_proposal(model, vote.anchor) != Some((vote.proposal, Some(decision)))
            || class.artifact_root != vote.proposal.artifact_root || class.registered_daa >= vote.proposal.deadline_exclusive
            || (vote.proposal.readout.final_norm == u16::MAX && decision != opened)
            || route.aux_row::<Hash64>(TABLE, &key(b'o', &model.as_bytes())) == Some(decision)
        {
            return None;
        }
        Some((position, vote.anchor, decision, opened))
    }

    /// Recovery only. The live YES chain can bypass an earlier conflicted
    /// opening. Scan retained ballots once for all models, never once per
    /// allocation. These ranks can corroborate a listing, never create one.
    pub(crate) fn first_exec_opening_ranks(&self) -> Option<std::collections::BTreeMap<Hash64, u64>> {
        let mut ranks = std::collections::BTreeMap::new();
        let Some(route) = self.kernel_route.as_ref() else { return Some(ranks) };
        let head: Option<(Hash64, u64)> = route.aux_row(TABLE, OPENING_HEAD);
        for ((_, k), raw) in route.aux.range((TABLE, vec![b'k'])..(TABLE, vec![b'l'])) {
            if k.len() != 65 { continue; }
            let vote = borsh::from_slice::<AdmissionDecision>(raw).ok()?;
            let p = vote.proposal;
            let model = p.model;
            if !vote.yes || p.generation != 1 || route.aux.contains_key(&(TABLE, key(b'z', &model.as_bytes())))
                || self.moe3_legacy_market_pending(model) || self.model_market(&model).is_some()
                || route.aux.contains_key(&(TABLE, retirement_key(super::moe3_migration::HISTORICAL, model)))
            {
                continue;
            }
            let Some(position) = self.first_lead_market_position(model) else { continue };
            let Some(market) = self.moe3_market(model) else { continue };
            let block = Hash64::from_slice(&k[1..]);
            // A YES reported against a first NO is evidence, not approval.
            if self.first_exec_proposal(model, vote.anchor) != Some((p, Some(block))) { continue; }
            let Some(class) = self.class(&model) else { continue };
            if class.artifact_root != p.artifact_root || class.registered_daa >= p.deadline_exclusive
                || route.aux_row::<Hash64>(TABLE, &key(b'o', &model.as_bytes())) == Some(block)
            {
                continue;
            }
            // ACTIVE is written for direct markets too. A registered HEX64
            // class can open directly only in its own YES block. A later
            // close of the whole market is a migration, even with no holders.
            let Some(opened) = self.admission_index::<Hash64>(super::moe3_migration::ACTIVE, model) else { continue };
            if p.readout.final_norm == u16::MAX && opened != block { continue; }
            market.effective_reserve().ok()?;
            let rank = crate::palw_bond_budget_v1::first_exec::opening_rank(position)?;
            if position > head?.1 || ranks.insert(model, rank).is_some() { return None; }
        }
        Some(ranks)
    }
}

/// Selected block order, independent of node time and DAA jumps. Models
/// opened by a single block share a rank. Re-registration cannot move it.
pub(super) fn note_opening(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, model: Hash64) -> Result<(), PalwStateV2Error> {
    if builder.params.first_lead_policy.is_none()
        || builder.params.first_lead_testnet12.is_some_and(|f| point.daa_score < f.activation_daa)
    {
        return Ok(());
    }
    let route = builder.state.kernel_route.as_ref().ok_or(PalwStateV2Error::DeltaMismatch("missing market opening ledger"))?;
    let key = [OPENING_PREFIX, model.as_byte_slice()].concat();
    if route.aux.contains_key(&(TABLE, key.clone())) {
        return Err(PalwStateV2Error::DeltaMismatch("duplicate first Lead opening"));
    }
    let head = route.aux.get(&(TABLE, OPENING_HEAD.to_vec()))
        .map(|bytes| borsh::from_slice::<(Hash64, u64)>(bytes)).transpose()
        .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid opening history"))?;
    let position = match head {
        None => 0,
        Some((block, rank)) if block == point.block => rank,
        Some((_, rank)) => rank.checked_add(1).ok_or(PalwStateV2Error::DeltaMismatch("opening position overflow"))?,
    };
    if head != Some((point.block, position)) {
        builder.write_kernel_row_encoded_v1(TABLE, OPENING_HEAD, Some(&(point.block, position)))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&position))?;
    Ok(())
}

// This path is limited to a first MAD2 YES. Moving an old market,
// reapproval and genesis installation must not recreate a first right.
fn note_admitted_opening(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2,
    model: Hash64, generation: u64, anchor: Hash64) -> Result<(), PalwStateV2Error> {
    note_opening(builder, point, model)?;
    if generation == 1 && builder.params.first_exec_at(point.daa_score).is_some() {
        let position = builder.state.first_lead_market_position(model)
            .ok_or(PalwStateV2Error::DeltaMismatch("missing first EXEC opening position"))?;
        builder.bond_budget_op(palw_bond_budget_fold_v1::PalwBudgetGrowthV1::point(), |b, _, j| {
            crate::palw_bond_budget_v1::first_exec::on_admitted_opening(b, model, position, anchor, point.daa_score, j)
        })?.ok_or(PalwStateV2Error::InvalidParams("first EXEC requires a budget"))?
            .map_err(PalwStateV2Error::InvalidParams)?;
    }
    Ok(())
}

/// Assign after the last accepted opening so ties use model ID. A common
/// PREPARED also starts the clock for an already funded listing, even at
/// the last block of an epoch. The pre-block tick alone credits the carve.
pub(super) fn finish_listings(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2) -> Result<(), PalwStateV2Error> {
    let Some(fence) = builder.params.first_exec_at(point.daa_score)
    else { return Ok(()) };
    let head: Option<(Hash64, u64)> = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, OPENING_HEAD));
    // Recurring VSS advances after the income tick. Use this exact
    // carrier clock so a Ready at the last selected point of an epoch
    // starts protection here. Only a later child may bind the signed Job.
    let resident_ready = match (&builder.extras.exec_carrier, point.blue_score.checked_add(1)) {
        (Some(Ok(carrier)), Some(blue)) if carrier.block() == point.block => builder.state
            .first_exec_resident_ready(carrier.inclusion_window().rate_clock_ms, blue, point.daa_score)
            .map_err(|_| PalwStateV2Error::DeltaMismatch("invalid selected recurring Ready"))?,
        _ => None,
    };
    if resident_ready != Some(true) && !head.is_some_and(|(block, _)| block == point.block)
        && builder.state.tb1_common_preparation_assignment(point.block).is_none()
    {
        return Ok(());
    }
    let params = builder.params;
    let mirror = params.bond_budget().ok_or(PalwStateV2Error::InvalidParams("missing EXEC budget"))?;
    let price = fence.quote(params.first_lead_policy.ok_or(PalwStateV2Error::InvalidParams("missing EXEC quote"))?);
    let cut = builder.extras.current_protocol_cut;
    let n = builder.state.bond_budget().map_or(0, |b| b.models.len());
    builder.bond_budget_op(palw_bond_budget_fold_v1::PalwBudgetGrowthV1::rows(n.saturating_add(1)), |book, state, j| {
        crate::palw_bond_budget_v1::first_exec::tick_at(book, state, mirror, fence, price, point.daa_score, cut, 0, resident_ready, j)
    })?.ok_or(PalwStateV2Error::InvalidParams("missing first EXEC budget"))?
        .map_err(PalwStateV2Error::InvalidParams)
}

pub(super) fn activate_genesis_models(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    models: &[(Hash64, Hash64)],
) -> Result<(), PalwStateV2Error> {
    let cut = builder.extras.current_protocol_cut.ok_or(PalwStateV2Error::DeltaMismatch("missing model activation"))?;
    // process_genesis keeps ordinary BFT registration disabled during
    // initial class registration. A reviewed zero cut still has to open
    // those exact markets now, before its first child observes an active parent.
    let initial = cut == 0 && point.daa_score == 0 && point.blue_score == 0
        && parent.last_point().is_none() && builder.params.genesis_exec.is_some()
        && builder.extras.common_admission_from_daa == Some(0);
    if (!initial && !builder.extras.private_common_admission) || point.daa_score < cut || models.is_empty() {
        return Err(PalwStateV2Error::DeltaMismatch("incomplete autonomous genesis profile"));
    }
    if parent.last_point().is_some_and(|p| p.daa_score >= cut) {
        return Ok(());
    }
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, point)?;
    for &(model, artifact) in models {
        super::moe3_migration::begin_genesis_market(builder, point, model, artifact)?;
        if builder.state.moe3_market(model).is_some() {
            // A later market cut cannot relist the original Genesis pools.
            if builder.extras.t13_market_1.is_some() && builder.extras.batch_auction.is_some_and(|p| p.activation_daa == 0) {
                super::moe3_order::batch::venue::opened(builder, point, model)?;
            }
            note_opening(builder, point, model)?;
        }
    }
    Ok(())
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
        || vote.proposal.model != model
        || builder.state.common_admission_conflict(vote.anchor).is_some()
        || point.daa_score >= vote.proposal.deadline_exclusive
        || head != Some((vote.anchor, vote.proposal.generation))
        || builder.state.retired_artifact(vote.proposal.artifact_root)
        || !builder.state.canonical_registration_matches(vote.anchor, &vote.proposal, object, kernel)?
    {
        return Err(refused("registration differs from the current approved execution contract"));
    }
    if builder.extras.private_model_burns.iter().any(|control| control.receipt.class() == model && control.receipt.paused())
        || builder.state.common_model_stopped(model)
    {
        return Err(refused("model stopped at registration"));
    }
    let identity = if builder.extras.bondless_model_registration {
        if !mad2_admission::identity::matches(&vote.proposal, object)
            || builder.state.read_moe3_market(model)?.is_some()
            || point.daa_score == 0
        {
            return Err(refused("changed W15 proposal, identity or existing market"));
        }
        let (terms, pk, _, source, proof) = mad2_admission::identity::disclosure(object).ok_or_else(|| refused("missing identity"))?;
        Some(((block, vote.proposal.registration_ref, pk.to_vec(), source, terms), proof.map(|p| p.grant)))
    } else { None };
    if builder.state.read_moe3_market(model)?.is_none() {
        builder.state.require_unopened_market(model)?;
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
        super::moe3_order::batch::venue::opened(builder, point, model)?;
        note_admitted_opening(builder, point, model, vote.proposal.generation, vote.anchor)?;
    }
    if builder.extras.current_protocol_cut.is_some_and(|cut| point.daa_score >= cut) {
        link_live_approval(builder, model, block)?;
    }
    if let Some((identity, grant)) = identity {
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(HF_FEE, model), Some(&grant))?;
        builder.write_kernel_row_encoded_v1(TABLE, &[REGISTRANT_ID, model.as_byte_slice()].concat(), Some(&identity))?;
    }
    builder.write_kernel_row(TABLE, key(b'v', &model.as_bytes()), Some(borsh::to_vec(&block).expect("decision pointer")))?;
    builder.write_kernel_row(TABLE, key(b'o', &model.as_bytes()), None)
}

/// The selected fold must reach the same decision even for an update
/// imported from another producer. The autonomous genesis list is attached
/// by the native processor only under the Mainnet addition/stop contract.
pub(super) fn check_fold_addition(
    builder: &TransitionBuilder<'_>, model: Hash64, daa: u64,
) -> Result<(), PalwStateV2Error> {
    if builder.extras.bondless_model_registration && builder.state.class(&model).is_some_and(|r| r.registered_daa == 0) {
        return Err(PalwStateV2Error::DeltaMismatch("initial model cannot be added a second time"));
    }
    if builder.extras.autonomous_genesis_models.is_some() || builder.params.first_exec_at(daa).is_some() {
        builder.state.check_registration_wait(model, daa).map_err(PalwStateV2Error::DeltaMismatch)?;
    }
    if let Some(genesis) = &builder.extras.autonomous_genesis_models {
        if genesis.iter().any(|(id, _)| *id == model) {
            return Err(PalwStateV2Error::DeltaMismatch("genesis model cannot be added a second time"));
        }
        builder.state.check_new_model_addition(model, daa, builder.extras.current_protocol_cut)
            .map_err(PalwStateV2Error::DeltaMismatch)?;
    }
    Ok(())
}

pub(super) fn record_opening(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    p: &AdmissionProposal,
) -> Result<(), PalwStateV2Error> {
    if (builder.extras.autonomous_genesis_models.is_some() || builder.params.first_exec_at(point.daa_score).is_some())
        && !builder.state.opening_matches_selected_history(p, point.daa_score)
    {
        return Err(PalwStateV2Error::DeltaMismatch("MAD2 opening no longer matches the selected proposal history"));
    }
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
    builder.write_kernel_row(TABLE, key(b'j', &point.block.as_bytes()), Some(borsh::to_vec(&p).expect("bounded proposal")))?;
    if let Some(schedule) = builder.params.first_exec_at(point.daa_score)
        && builder.state.first_exec_plan_live(p.model, point.block, point.daa_score)
    {
        builder.bond_budget_op(palw_bond_budget_fold_v1::PalwBudgetGrowthV1::point(), |book, _, j| {
            crate::palw_bond_budget_v1::first_exec::plan_with_limit(book, p.model, point.block, p.deadline_exclusive, schedule.slots(), j)
        })?.ok_or(PalwStateV2Error::InvalidParams("first EXEC requires a budget"))?
            .map_err(PalwStateV2Error::InvalidParams)?;
    }
    Ok(())
}

// Only one pending disclosure per model. Superseding an expired generation
// replaces this row. It cannot be reused by a different anchor or branch.
pub(super) fn stage_hf(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, p: &AdmissionProposal,
    window: Option<u64>, raw: Vec<u8>,
) -> Result<(), PalwStateV2Error> {
    if !builder.extras.bondless_model_registration || builder.state.class(&p.model).is_some() {
        return Err(PalwStateV2Error::DeltaMismatch("unexpected HF proposal"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(HF_PENDING, p.model), Some(&(point.block, window, raw)))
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
    if !vote.yes && vote.proposal.generation == 1
        && builder.params.first_exec_at(point.daa_score).is_some()
    {
        builder.bond_budget_op(palw_bond_budget_fold_v1::PalwBudgetGrowthV1::point(), |book, _, j| {
            crate::palw_bond_budget_v1::first_exec::reject_plan(book, model, vote.anchor, j)
        })?.ok_or(PalwStateV2Error::InvalidParams("first EXEC requires a budget"))?
            .map_err(PalwStateV2Error::InvalidParams)?;
    }
    let hex64_opening = builder.state.registered_hex64_opening_matches(model, vote.anchor);
    if hex64_opening {
        builder.write_kernel_row(TABLE, retirement_key(REGISTERED_HEX64_OPENING, model), None)?;
    }
    if vote.yes && !builder.state.retired_artifact(vote.proposal.artifact_root) && !builder.state.common_model_stopped(vote.proposal.model) {
        let registered = builder.state.class(&model).is_some_and(|r| r.artifact_root == vote.proposal.artifact_root)
            && builder.state.tir_class_v1(&model).is_some();
        let installed = builder.state.read_moe3_market(model)?.is_some();
        if current && installed && !registered {
            return Err(PalwStateV2Error::DeltaMismatch("market reapproval differs from its registered artifact"));
        }
        if current && hex64_opening && registered && !installed && !builder.state.moe3_legacy_market_pending(model) {
            builder.state.require_unopened_market(model)?;
            builder.state.check_registered_hex64_market(model)?;
            if builder.state.registered_market_requires_migration(model) {
                super::moe3_migration::begin_whole_market(builder, point, model, vote.proposal.artifact_root)?;
            } else {
                super::moe3_migration::close_unused_whole_market(builder, point, model)?;
                builder.write_kernel_row_encoded_v1(TABLE, &key(b'n', &model.as_bytes()), Some(&MarketAmounts::at_registration()))?;
                super::moe3_order::batch::venue::opened(builder, point, model)?;
                note_admitted_opening(builder, point, model, vote.proposal.generation, vote.anchor)?;
            }
        }
        // Reapproval on an already initialized market leaves inventory, balances,
        // and the original registration intact. A NO never consumes a live approval.
        let existing = registered && (builder.state.moe3_market(model).is_some() || builder.state.moe3_legacy_market_pending(model));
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
    builder.write_kernel_row(TABLE, key(b'k', &point.block.as_bytes()), Some(borsh::to_vec(&vote).expect("bounded ballot")))?;
    if builder.extras.bondless_model_registration && builder.state.class(&model).is_none() {
        let (anchor, window, bytes): PendingHf = builder.state.admission_index(HF_PENDING, model)
            .ok_or(PalwStateV2Error::DeltaMismatch("missing selected HF proposal"))?;
        if anchor != vote.anchor { return Err(PalwStateV2Error::DeltaMismatch("wrong HF generation")); }
        builder.write_kernel_row(TABLE, retirement_key(HF_PENDING, model), None)?;
        if vote.yes {
            // The opening already passed the bounded native scanner and signature checks.
            let object = borsh::from_slice(&bytes).map_err(|_| PalwStateV2Error::DeltaMismatch("invalid HF execution descriptor"))?;
            super::objects::install_execution_model(builder, point, &object, window)?;
        }
    }
    Ok(())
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
    let (first_block, first) = builder.state.first_admission_decision(opposite.anchor).ok_or_else(|| invalid.clone())?;
    if first.anchor != opposite.anchor || first.proposal != opposite.proposal || first.yes == opposite.yes
        || point.daa_score >= builder.state.admission_index::<u64>(EVIDENCE_END, first.anchor).unwrap_or(first.proposal.deadline_exclusive) || builder.state.common_admission_conflict(first.anchor).is_some()
    {
        return Err(PalwStateV2Error::DeltaMismatch("MAD2 conflict no longer open for this proposal"));
    }
    if let Some(authority) = builder.state.frozen_admission_authority(first.anchor) {
        use crate::palw_tb1::mad2_quorum::Witness;
        let left: Vec<u8> = builder.state.admission_index(DECISION_WITNESS, first_block).ok_or_else(|| invalid.clone())?;
        let right: Vec<u8> = builder.state.admission_index(DECISION_WITNESS, point.block).ok_or_else(|| invalid.clone())?;
        let left = Witness::decode(&left).ok_or_else(|| invalid.clone())?;
        let right = Witness::decode(&right).ok_or_else(|| invalid.clone())?;
        let slots: std::collections::BTreeSet<_> = left.slots().collect();
        for slot in right.slots().filter(|slot| slots.contains(slot)) {
            bmr1::model_service::report(builder, authority.block, slot, first.anchor, point.block)?;
        }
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
        || (match terms.action {
            review::Action::Reject { .. } => builder.state.bmr1_opening_assets(terms.case_id).map(|opening| opening.authority),
            review::Action::Open => builder.state.mad2_admission_authority(),
        }) != Some(case.authority())
        || !builder.state.review_context(&terms, review_limit(builder.extras.bmr1_policy, builder.extras.model_review_limit_daa)).is_some_and(|context| context.admits(terms, point.daa_score))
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
        || ballot.market.effective_reserve().is_err()
        || builder.state.bmr1_retirement(ballot.model).is_some()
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
    if builder.extras.bmr1_policy.is_some() {
        bmr1::qf1::record_retirement(builder, record.burned_misaka_sompi().ok_or_else(invalid)?,
            ballot.receipts.unissued_budget_sompi)?;
    }
    builder.write_kernel_row(TABLE, key(b'n', &ballot.model.as_bytes()), None)?;
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(retired_index::MODEL, ballot.model), Some(&record))?;
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(retired_index::ARTIFACT, ballot.artifact), Some(&ballot.model))
}

pub(super) fn apply_safety(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    control: &mad2_admission::control::Control,
) -> Result<(), PalwStateV2Error> {
    if builder.extras.autonomous_genesis_models.is_some() {
        if point.daa_score >= control.deadline {
            return Err(PalwStateV2Error::DeltaMismatch("expired autonomous model stop"));
        }
        if !matches!(control.action, mad2_admission::control::Action::Stop { .. }) {
            return Err(PalwStateV2Error::DeltaMismatch("release outside autonomous model authority"));
        }
    }
    if builder.extras.t12_model_authority_cut.is_some_and(|cut| point.daa_score >= cut)
        && !matches!(control.action, mad2_admission::control::Action::Stop { .. })
    {
        return Err(PalwStateV2Error::DeltaMismatch("release outside migrated T12 authority"));
    }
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

#[derive(Clone)]
pub struct ModelEvidence {
    anchor: Hash64,
    marker: Hash64,
    material: EvidenceMaterial,
}

#[derive(Clone)]
enum EvidenceMaterial {
    Settled { slot: u32, evidence: Hash64 },
    Commitment,
    Member { slot: u32, yes: bool, signature: Vec<u8> },
    Opposing { yes: Vec<u8>, no: Vec<u8>, seats: Vec<u32>, pair: Option<([u8; 64], [u8; 64])> },
}

impl PalwChainStateV2 {
    pub fn mad2_opposing_evidence(&self, evidence_block: Hash64) -> Option<Vec<u8>> {
        self.admission_index(EVIDENCE_PAIR, evidence_block)
    }

    pub fn model_evidence_deadline(&self, anchor: Hash64) -> Option<u64> { self.admission_index(EVIDENCE_END, anchor) }

    fn member_signature(&self, anchor: Hash64, slot: u32, yes: bool) -> Option<Vec<u8>> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &member_key(anchor, slot, yes))
    }

    fn evidence_proposal(&self, anchor: Hash64) -> Option<AdmissionProposal> {
        self.first_admission_decision(anchor).map(|(_, first)| first.proposal)
            .or_else(|| self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'j', &anchor.as_bytes())))
    }

    fn model_evidence_update(&self, txs: &[crate::tx::Transaction], network: [u8; 64], daa: u64)
        -> Option<([u8; 64], Qf1TerminalUpdate)> {
        use crate::palw_tb1::{mad2_quorum::Witness, mad2_admission::{carrier, evidence_digest}};
        if let Some(bytes) = carrier(txs, mad2_admission::SETTLED_TAG) {
            let (anchor, slot) = bytes.split_first_chunk()?;
            let anchor = Hash64::from_bytes(*anchor);
            let slot = u32::from_be_bytes(slot.try_into().ok()?);
            let authority = self.frozen_admission_authority(anchor)?;
            let proof = self.mad2_seat_report(authority.block, slot, anchor)?;
            let judgement = mad2_admission::member_judgement_id(authority.block, slot, anchor, proof);
            let lot = self.mad2_court_lot(authority.block, slot, anchor).ok()??;
            let (owner, _, _, _) = self.mad2_service_seat(authority.block, slot)?;
            let collection = self.bmr1_court_collection(judgement)?;
            if collection.claim != authority.block || collection.funding != lot.bond || collection.lot_index != lot.index
                || collection.offence.purpose != crate::palw_bmr1::Purpose::CommonService
                || collection.offence.defendant != owner || collection.offence.model != authority.block
                || collection.offence.collected != collection.offence.ceiling { return None; }
            let material = EvidenceMaterial::Settled { slot, evidence: proof };
            return Some((judgement.as_bytes(), Qf1TerminalUpdate::ModelEvidence(ModelEvidence { anchor, marker: judgement, material })));
        }
        if let Some(bytes) = carrier(txs, mad2_admission::MEMBER_TAG) {
            let witness = Witness::decode(bytes)?;
            let anchor = Hash64::from_bytes(*witness.quorum.first_chunk()?);
            let yes = *witness.quorum.get(64)? == 1;
            let proposal = self.evidence_proposal(anchor)?;
            if daa >= proposal.deadline_exclusive { return None; }
            let (slots, qc) = mad2_admission::evidence_signers(bytes, network, self.frozen_admission_authority(anchor)?, &proposal, anchor, yes)?;
            let &[slot] = slots.as_slice() else { return None; };
            if qc.is_some() || self.member_signature(anchor, slot, yes).is_some() { return None; }
            let marker = evidence_digest(anchor, bytes);
            let material = EvidenceMaterial::Member { slot, yes, signature: witness.signature_for_slot(slot)?.to_vec() };
            return Some((marker.as_bytes(), Qf1TerminalUpdate::ModelEvidence(ModelEvidence { anchor, marker, material })));
        }
        if let Some(bytes) = carrier(txs, mad2_admission::COMMIT_TAG) {
            let (anchor, digest) = bytes.split_first_chunk()?;
            let anchor = Hash64::from_bytes(*anchor);
            let digest: &[u8; 64] = digest.try_into().ok()?;
            let marker = evidence_digest(anchor, digest);
            if daa >= self.evidence_proposal(anchor)?.deadline_exclusive || self.model_evidence_deadline(anchor).is_none()
                || self.admission_index::<Hash64>(TIMELY, marker).is_some() { return None; }
            return Some((marker.as_bytes(), Qf1TerminalUpdate::ModelEvidence(ModelEvidence { anchor, marker, material: EvidenceMaterial::Commitment })));
        }
        let bytes = carrier(txs, mad2_admission::EVIDENCE_TAG)?;
        let (size, proofs) = bytes.split_first_chunk()?;
        let (yes, no) = proofs.split_at_checked(u32::from_be_bytes(*size) as usize)?;
        let anchor = Hash64::from_bytes(*Witness::decode(yes)?.quorum.first_chunk()?);
        let proposal = self.evidence_proposal(anchor)?;
        let authority = self.frozen_admission_authority(anchor)?;
        if daa >= self.model_evidence_deadline(anchor)? { return None; }
        let first = self.first_admission_decision(anchor);
        for (decision, proof) in [(true, yes), (false, no)] {
            if daa >= proposal.deadline_exclusive && self.admission_index::<Hash64>(TIMELY, evidence_digest(anchor, evidence_digest(anchor, proof).as_byte_slice())) != Some(anchor) {
                let witness = Witness::decode(proof)?;
                if witness.signer_rows().all(|(slot, signature)| self.member_signature(anchor, slot, decision).as_deref() == Some(signature)) { continue; }
                let (block, previous) = first?;
                if previous.yes != decision || self.admission_index::<Vec<u8>>(DECISION_WITNESS, block)?.as_slice() != proof { return None; }
            }
        }
        let (positive, y) = mad2_admission::evidence_signers(yes, network, authority, &proposal, anchor, true)?;
        let (negative, n) = mad2_admission::evidence_signers(no, network, authority, &proposal, anchor, false)?;
        let intersection: Vec<_> = positive.into_iter().filter(|slot| negative.binary_search(slot).is_ok()).collect();
        if intersection.is_empty() { return None; }
        let marker = evidence_digest(anchor, bytes);
        let new_conflict = y.zip(n).filter(|_| self.common_admission_conflict(anchor).is_none());
        if new_conflict.is_none() && intersection.iter().all(|slot| self.mad2_seat_reported(authority.block, *slot, anchor)) { return None; }
        let material = EvidenceMaterial::Opposing { yes: yes.to_vec(), no: no.to_vec(), seats: intersection, pair: new_conflict };
        Some((marker.as_bytes(), Qf1TerminalUpdate::ModelEvidence(ModelEvidence { anchor, marker, material })))
    }
}

pub(super) fn apply_model_evidence(builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, evidence: ModelEvidence)
    -> Result<(), PalwStateV2Error> {
    let anchor = evidence.anchor;
    let invalid = || PalwStateV2Error::DeltaMismatch("MAD2 evidence outside frozen duty");
    let proposal = builder.state.evidence_proposal(anchor).ok_or_else(invalid)?;
    let authority = builder.state.frozen_admission_authority(anchor).ok_or_else(invalid)?;
    if !matches!(&evidence.material, EvidenceMaterial::Settled { .. })
        && point.daa_score >= builder.state.model_evidence_deadline(anchor).ok_or_else(invalid)? { return Err(invalid()); }
    let (yes, no, seats, pair) = match evidence.material {
        EvidenceMaterial::Settled { slot, evidence } => {
            return bmr1::model_service::settle_case(builder, authority.block, slot, anchor, evidence);
        }
        EvidenceMaterial::Commitment => {
            if point.daa_score >= proposal.deadline_exclusive { return Err(invalid()); }
            return builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(TIMELY, evidence.marker), Some(&anchor));
        }
        EvidenceMaterial::Member { slot, yes, signature } => {
            if point.daa_score >= proposal.deadline_exclusive { return Err(invalid()); }
            if builder.state.member_signature(anchor, slot, !yes).is_some() {
                bmr1::model_service::report(builder, authority.block, slot, anchor, point.block)?;
            }
            bmr1::model_service::record_response(builder, authority.block, slot, point.daa_score)?;
            return builder.write_kernel_row_encoded_v1(TABLE, &member_key(anchor, slot, yes), Some(&signature));
        }
        EvidenceMaterial::Opposing { yes, no, seats, pair } => (yes, no, seats, pair),
    };
    let payload = mad2_admission::opposing_evidence_payload(&yes, &no).map_err(|_| invalid())?;
    builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(EVIDENCE_PAIR, point.block), Some(&payload))?;
    for slot in seats {
        bmr1::model_service::report(builder, authority.block, slot, anchor, point.block)?;
    }
    if let Some((positive, negative)) = pair {
        let first = builder.state.first_admission_decision(anchor);
        let first_yes = first.is_none_or(|(_, record)| record.yes);
        if first.is_none() {
            // Both certificates arrived as evidence in the same real block. Retain
            // the original opening and give neither certificate an approval row.
            return builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(CONFLICT, anchor), Some(&(point.block, point.block)));
        }
        let opposite = AdmissionDecision { anchor, proposal, yes: !first_yes, marker: if first_yes { negative } else { positive } };
        // Store the native witness at the decision block; the separately indexed
        // evidence carrier retains both subsets if the first certificate differed.
        builder.write_kernel_row_encoded_v1(TABLE, &retirement_key(DECISION_WITNESS, point.block), Some(if first_yes { &no } else { &yes }))?;
        record_conflict(builder, point, &opposite)?;
    }
    Ok(())
}
pub(super) const EVIDENCE_PAIR: &[u8] = b"MAD2/evidence-pair/";

pub(super) const MEMBER: &[u8] = b"MAD2/member-vote/";
fn member_key(anchor: Hash64, slot: u32, yes: bool) -> Vec<u8> {
    [MEMBER, anchor.as_byte_slice(), &slot.to_be_bytes(), &[u8::from(yes)]].concat()
}
