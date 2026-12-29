//! Selected descendant confirmation for an actual post-Court candidate.
use super::{AwardReceipt, row};
use crate::{
    Hash64,
    config::params::Params,
    palw_gc2::{WorkContext, header::Gc2AcceptedAncestryV1, profile::IsolatedGc2Manifest},
    palw_native_resource_v1::{
        NativeChainStateV1, NativeDemandLeaseV1,
        reserve_native_pending_requests_v1,
    },
    palw_state_v2::{
        PalwBlockContextV2, PalwChainStateV2,
        gc2_certification::SelectedCertificationReceipt,
        gc2_original_receipt::OriginalSource,
        qf1_terminal_court::TABLE,
    },
};
use kaspa_math::Uint512;
use super::gc2_discovery::Gc2Search;
pub use super::gc2_discovery::Gc2Search as Gc2ConfirmationSearchV1;
mod minimal_source;
mod follow_on;
mod follow_on_monitor;
pub use follow_on_monitor::{MinimalFollowOnCursorV1, MinimalSourceWatchV1};
pub use follow_on::FollowOnEstimate;
pub use minimal_source::{MinimalRewardSourceProofV1, MinimalSourceConfirmationV1,
    prepare_minimal_source_confirmation_v1, validate_minimal_source_activation_v1};
use std::io::{self, Error, ErrorKind};

fn invalid(why: &'static str) -> Error { Error::new(ErrorKind::InvalidData, why) }
fn pending(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Error {
    Error::new(ErrorKind::WouldBlock, why)
}

/// These are deterministic selected-state outcomes, never missing local IO.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Gc2ConfirmationPendingV1 {
    OwnGateCMissing,
    ContractOrFault,
    BoundedPositiveWitnessBelowThreshold,
}

pub enum Gc2ConfirmationOpeningV1<'a> {
    Legacy,
    Pending(Gc2ConfirmationPendingV1),
    Prepared(Gc2ConfirmationRequestV1<'a>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConfirmationPurpose { MonetaryRelease, MinimalSource }
#[derive(Clone, Debug, Eq, PartialEq)]
enum ConfirmationOrigin {
    MonetaryAward(AwardReceipt),
    MinimalFinal(crate::palw_state_v2::court6h::VerifiedMinimalFinalV1),
}
impl ConfirmationOrigin {
    fn block(&self)->Hash64 {match self {Self::MonetaryAward(a)=>a.block,Self::MinimalFinal(f)=>f.block()}}
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Binding {
    purpose: ConfirmationPurpose,
    profile: Hash64,
    claim: Hash64,
    selected_parent: Hash64,
    parent_inner_root: Hash64,
    candidate: Hash64,
    candidate_daa: u64,
    pre_maturity_inner_root: Hash64,
}

/// Only the ordinary core transition can construct this request. The borrowed
/// states remain owned by the retained parent and TransitionBuilder throughout
/// the native callback. No full current-state clone is necessary.
pub struct Gc2ConfirmationRequestV1<'a> {
    parent: &'a PalwChainStateV2,
    current: &'a PalwChainStateV2,
    binding: Binding,
    manifest: IsolatedGc2Manifest,
    source: OriginalSource,
    own: SelectedCertificationReceipt,
    origin: ConfirmationOrigin,
    search: Gc2Search,
    page: Vec<Hash64>,
    after: Hash64,
    capacity: usize,
    max_award_bytes: usize,
    _read_workspace: Option<NativeDemandLeaseV1>,
}

// The parent supplies completed work. The candidate may suspend that work,
// never add its own publication, expiry or Court dismissal to its witness.
pub(in crate::palw_state_v2) fn retained_confirmation(
    parent: &PalwChainStateV2, current: &PalwChainStateV2, work: Hash64,
) -> io::Result<Option<SelectedCertificationReceipt>> {
    let Some(previous) = parent.gc2_confirmation_receipt(work)? else { return Ok(None) };
    if std::ptr::eq(parent, current) { return Ok(Some(previous)); }
    current.with_final_reads(|| {
        let selected = current.gc2_selected_certification_receipt(work)?;
        if selected != Some(previous) {
            return Err(invalid("GC2 confirmation changed selected owner within candidate"));
        }
        Ok(current.qf1_confirmation_clear(previous.original)?.then_some(previous))
    })
}

fn award_at(
    state: &PalwChainStateV2, claim: Hash64, maximum: usize,
) -> io::Result<Option<AwardReceipt>> {
    let Some(route) = &state.kernel_route else { return Ok(None) };
    let Some(raw) = route.aux.get(&(TABLE, row(b'r', claim.as_byte_slice()))) else {
        return Ok(None);
    };
    if raw.len() > maximum { return Err(invalid("GC2 monetary R exceeds original custody bound")); }
    let award: AwardReceipt = borsh::from_slice(raw)?;
    award.check_conservation().map_err(invalid)?;
    Ok(Some(award))
}

/// Called after the existing D-only forfeiture branch, after charged custody
/// preflight, and before any service/market/POSITION mutation. This constructor
/// does not claim that Court/budget/Ticket/Fault/maturity-receipt gates passed.
pub(in crate::palw_state_v2) fn prepare_gc2_confirmation_v1<'a>(
    parent: &'a PalwChainStateV2,
    current: &'a PalwChainStateV2,
    budget: super::DeferredMaturityBudget,
    claim: Hash64,
    point: PalwBlockContextV2,
) -> io::Result<Gc2ConfirmationOpeningV1<'a>> {
    let terms = parent.kernel_route.as_ref()
        .and_then(|route| super::super::qf1_terminal_court::deferred_award_contract(route, claim))
        .ok_or_else(|| invalid("GC2 confirmation lacks original economic depth"))?;
    let (_, _, max_progress) = budget.bounds(terms.economic_depth).map_err(invalid)?;
    let max_award_bytes = budget.max_custody_bytes;
    // Fixed-width original/profile/certificate/R reads. This lease is local
    // allocation ownership, NOT a claim of protocol service/retained payment.
    let authority_bound = |state: &PalwChainStateV2| -> io::Result<usize> {
        state.kernel_route.as_ref().map_or(
            Ok(crate::palw_state_v2::gc2_original_receipt::MAX_AUTHORIZATION_READ_BYTES),
            crate::palw_state_v2::gc2_original_receipt::authorization_read_bound,
        )
    };
    let fixed = authority_bound(parent)?.checked_add(authority_bound(current)?)
        .and_then(|n| n.checked_add(2 * std::mem::size_of::<AwardReceipt>()))
        .and_then(|n| n.checked_add(2 * std::mem::size_of::<SelectedCertificationReceipt>()))
        .and_then(|n| n.checked_add(32 * 160))
        .and_then(|n|n.checked_add(max_progress.checked_mul(4)?))
        .ok_or_else(|| pending("GC2 fixed request workspace overflow"))?;
    let workspace = reserve_native_pending_requests_v1(fixed as u64)
        .map_err(|error| pending(error.to_string()))?;
    let source = parent.gc2_original_source(claim)?;
    if current.gc2_original_source(claim)? != source {
        return Err(invalid("GC2 original source changed within maturity candidate"));
    }
    let Some(source) = source else { return Ok(Gc2ConfirmationOpeningV1::Legacy) };
    let parent_point = parent.last_point().ok_or_else(|| invalid("GC2 maturity has no selected parent"))?;
    if current.last_point() != Some(&point) || parent_point.block == point.block {
        return Err(invalid("GC2 confirmation request differs from actual candidate edge"));
    }
    let manifest = current.gc2_protocol_manifest()?
        .ok_or_else(|| invalid("GC2 current profile is missing"))?;
    if parent.gc2_protocol_manifest()? != Some(manifest) {
        return Err(invalid("GC2 original profile changed within candidate"));
    }
    source.check_manifest(&manifest)?;
    let profile = manifest.contract_id().map_err(|_| invalid("invalid GC2 profile identity"))?;
    if !crate::palw_gc2::registration::funds_court_fault(source.version)
        || current.gc2_consensus_fault_receipt(profile)?.is_some() {
        return Ok(Gc2ConfirmationOpeningV1::Pending(Gc2ConfirmationPendingV1::ContractOrFault));
    }
    let own = retained_confirmation(parent, current, source.subject.work_key)?;
    let Some(own) = own else {
        return Ok(Gc2ConfirmationOpeningV1::Pending(Gc2ConfirmationPendingV1::OwnGateCMissing));
    };
    if own.original != claim || own.attempt != source.subject.attempt
        || own.execution_anchor != source.work.execution_anchor
    {
        return Err(invalid("own Gate C differs from original full-width source"));
    }
    let award = award_at(current, claim, max_award_bytes)?
        .ok_or_else(|| invalid("GC2 target monetary R is missing"))?;
    if award_at(parent, claim, max_award_bytes)?.as_ref() != Some(&award)
        || award.work != source.subject.work_key || award.reservation != source.reservation
        || award.block == point.block || award.market_terminal.is_some()
    {
        return Err(invalid("GC2 target R differs from still-locked original award"));
    }
    let route=current.kernel_route.as_ref().ok_or_else(||invalid("missing selected confirmation state"))?;
    let limits = super::gc2_discovery::MonetaryLimits::for_original(
        budget, terms.economic_depth, source.work.genesis_hash, source.open_daa,
    ).map_err(invalid)?;
    limits.require_depth(manifest.confirmation_depth).map_err(invalid)?;
    let capacity = limits.capacity;
    let search = Gc2Search::open(route, claim, award.block, profile, capacity)?;
    let (page, after) = limits.page(&search, route, manifest.history.max_parent_reads)?;
    if let Some(owner) = &workspace { owner.materialized_v1(); }
    Ok(Gc2ConfirmationOpeningV1::Prepared(Gc2ConfirmationRequestV1 {
        parent,
        current,
        binding: Binding {
            purpose:ConfirmationPurpose::MonetaryRelease,
            profile, claim, selected_parent: parent_point.block,
            parent_inner_root: parent.state_root(), candidate: point.block,
            candidate_daa: point.daa_score, pre_maturity_inner_root: current.state_root(),
        },
        manifest, source, own, origin:ConfirmationOrigin::MonetaryAward(award), search, page, after, capacity, max_award_bytes,
        _read_workspace: workspace,
    }))
}

/// A strict selected-state capability. No Deserialize or public field setter.
pub struct Gc2SelectedWorkV1 {
    binding: Binding,
    work: Hash64,
    receipt: SelectedCertificationReceipt,
    context: WorkContext,
}

impl Gc2SelectedWorkV1 {
    pub fn execution_anchor(&self)->Hash64{self.context.execution_anchor}
}
impl Gc2ConfirmationRequestV1<'_> {
    pub fn selected_parent(&self) -> Hash64 { self.binding.selected_parent }
    pub fn claim(&self) -> Hash64 { self.binding.claim }

    /// A small, immutable projection, opened only from the exact wrapped
    /// commitment of an already accepted child on this selected path.
    pub fn open_anchor_award(
        &self, path: &Gc2AcceptedAncestryV1, state: &NativeChainStateV1, params: &Params,
    ) -> io::Result<Gc2AnchorAwardOpeningV1> {
        let anchor = path.anchor();
        let child = path.child();
        if path.tip() != self.selected_parent() || anchor.profile() != self.profile()
            || child.parent() != anchor.block()
            || params.isolated_gc2_profile().map(|profile| *profile.manifest()) != Some(self.manifest) {
            return Err(invalid("GC2 award opener has another selected lineage or local profile"));
        }
        state.check_gc2_protocol_profile(params.isolated_gc2_profile())?;
        if state.last_point().map(|point| point.block) != Some(anchor.block())
            || crate::palw_fork_choice_rule_e_leaf_v3::palw_committed_state_root_v2(state, params)
                != child.parent_palw_commitment() {
            return Err(invalid("GC2 native anchor does not open selected child commitment"));
        }
        let origin=match &self.origin {
            ConfirmationOrigin::MonetaryAward(_)=>award_at(state,self.claim(),self.max_award_bytes)?.map(ConfirmationOrigin::MonetaryAward),
            ConfirmationOrigin::MinimalFinal(_)=>state.minimal_native_final_receipt(self.claim())?.map(ConfirmationOrigin::MinimalFinal),
        };
        Ok(Gc2AnchorAwardOpeningV1 { profile: self.profile(), claim: self.claim(), anchor: anchor.block(),
            root: child.parent_palw_commitment(), origin })
    }
    pub fn award_block(&self) -> Hash64 { self.origin.block() }
    /// Separates local cache entries for legacy monetary R and native Final.
    pub fn origin_kind(&self)->u8 {match self.binding.purpose {ConfirmationPurpose::MonetaryRelease=>0,ConfirmationPurpose::MinimalSource=>1}}
    pub fn profile(&self) -> Hash64 { self.binding.profile }
    pub fn manifest(&self) -> &IsolatedGc2Manifest { &self.manifest }
    /// Recheck retained candidates first, then visit the next selected receipt page.
    pub fn work_keys(&self) -> impl Iterator<Item=Hash64> + '_ {
        self.search.keys().iter().chain(&self.page).copied()
    }

    /// Journal keys are hints only. The consensus receipt and immutable
    /// Original/G14/WORK/ATTEMPT owners must still agree across the edge.
    pub fn selected_work(&self, work: Hash64) -> io::Result<Option<Gc2SelectedWorkV1>> {
        if work == self.source.subject.work_key { return Ok(None) }
        let Some(receipt) = retained_confirmation(self.parent, self.current, work)? else {
            return Ok(None);
        };
        if receipt.original == self.own.original || receipt.attempt == self.own.attempt {
            return Err(invalid("GC2 confirmer aliases origin Claim or attempt"));
        }
        let source = self.current.gc2_original_source(receipt.original)?
            .ok_or_else(|| invalid("selected confirmer lacks immutable original source"))?;
        source.check_manifest(&self.manifest)?;
        if source.subject.work_key != work || source.subject.attempt != receipt.attempt
            || source.work.execution_anchor != receipt.execution_anchor
        {
            return Err(invalid("selected confirmer differs from immutable full-width source"));
        }
        Ok(Some(Gc2SelectedWorkV1 { binding: self.binding, work, receipt, context: source.work }))
    }

    /// The next page may overlap a retained positive hint. Only a WorkKey
    /// still counted on this exact candidate has already passed both
    /// selected views, ancestry and the historical opening. Evicted keys
    /// must be reconsidered in order under the existing replacement rule.
    pub fn next_selected_work(
        &self, witness: &Gc2ConfirmationWitnessV1, work: Hash64,
    ) -> io::Result<Option<Gc2SelectedWorkV1>> {
        if witness.binding != self.binding {
            return Err(invalid("GC2 confirmation witness belongs to another candidate"));
        }
        if already_counted(self.search.keys(), &witness.counted, work) {
            return Ok(None);
        }
        self.selected_work(work)
    }

    pub fn begin_witness(&self) -> io::Result<Gc2ConfirmationWitnessV1> {
        Gc2ConfirmationWitnessV1::new(self)
    }
}

/// Carries one checked R row (or authenticated absence), never a partial rewind.
#[derive(Clone)]
pub struct Gc2AnchorAwardOpeningV1 {
    profile: Hash64,
    claim: Hash64,
    anchor: Hash64,
    root: Hash64,
    origin: Option<ConfirmationOrigin>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CountedWork {
    work: Hash64,
    attempt: Hash64,
    certificate: Hash64,
    anchor: Hash64,
    weight_le: [u8; 64],
}

/// All collection capacities are derived from the original profile. There is
/// no complete-global-set claim. A bounded positive subset is a lower bound.
pub struct Gc2ConfirmationWitnessV1 {
    binding: Binding,
    own_certificate: Hash64,
    own_work: Hash64,
    required_work: Uint512,
    required_depth: u32,
    maximum_hints: usize,
    counted: Vec<CountedWork>,
    total: Uint512,
    depth: u32,
    _workspace: Option<NativeDemandLeaseV1>,
}

fn exact_vec<T>(maximum: usize) -> io::Result<Vec<T>> {
    let mut values = Vec::new();
    values.try_reserve_exact(maximum).map_err(|error| pending(error.to_string()))?;
    Ok(values)
}

impl Gc2ConfirmationWitnessV1 {
    fn new(request: &Gc2ConfirmationRequestV1<'_>) -> io::Result<Self> {
        let hints=request.capacity;
        let memory=hints.checked_mul(std::mem::size_of::<CountedWork>()+3*std::mem::size_of::<Hash64>())
            .and_then(|bytes|bytes.checked_add(std::mem::size_of::<Self>()))
            .ok_or_else(||pending("GC2 witness native workspace overflow"))?;
        let workspace = reserve_native_pending_requests_v1(memory as u64)
            .map_err(|error| pending(error.to_string()))?;
        let result = Self {
            binding: request.binding, own_certificate: request.own.certificate,
            own_work: request.source.subject.work_key,
            required_work: Uint512::from_le_bytes(request.manifest.confirmation_work_le),
            required_depth: request.manifest.confirmation_depth,
            maximum_hints: hints, counted: exact_vec(hints)?,
            total: Uint512::ZERO, depth: 0, _workspace: workspace,
        };
        if let Some(owner) = &result._workspace { owner.materialized_v1(); }
        if result.required_work == Uint512::ZERO || result.required_depth == 0 || hints == 0 {
            return Err(invalid("invalid original GC2 confirmation threshold/window"));
        }
        Ok(result)
    }

    pub fn threshold_satisfied(&self) -> bool {
        self.total >= self.required_work && self.depth >= self.required_depth
    }

    /// Native caller retains the corresponding C2 capture owner until final
    /// recheck. Core retains an Arc/lease through the eventual receipt writer.
    pub fn consider(
        &mut self, request: &Gc2ConfirmationRequestV1<'_>, work: Gc2SelectedWorkV1,
        lineage: &Gc2AcceptedAncestryV1, state: &NativeChainStateV1, native_params: &Params,
    ) -> io::Result<()> {
        let opening = request.open_anchor_award(lineage, state, native_params)?;
        self.consider_opening(request, work, lineage, &opening)
    }

    pub fn consider_opening(
        &mut self, request: &Gc2ConfirmationRequestV1<'_>, work: Gc2SelectedWorkV1,
        lineage: &Gc2AcceptedAncestryV1, opening: &Gc2AnchorAwardOpeningV1,
    ) -> io::Result<()> {
        if request.binding != self.binding || work.binding != self.binding {
            return Err(invalid("GC2 confirmation binding changed"));
        }
        if work.work == self.own_work { return Ok(()) }
        let (anchor_link,child_link)=(lineage.anchor(),lineage.child());
        if lineage.tip()!=self.binding.selected_parent || anchor_link.block()!=work.context.execution_anchor
            || anchor_link.profile()!=self.binding.profile || child_link.parent()!=anchor_link.block() {
            return Err(invalid("GC2 confirmation lineage differs from the current selected parent or anchor"));
        }
        if work.context.execution_anchor_state != child_link.parent_palw_commitment()
            || work.context.execution_anchor_order != anchor_link.effective_order()
            || (opening.profile, opening.claim, opening.anchor, opening.root)
                != (self.binding.profile, self.binding.claim, anchor_link.block(), child_link.parent_palw_commitment())
        {
            return Err(invalid("GC2 anchor differs from original context or installed profile"));
        }
        let Some(origin) = opening.origin.as_ref() else {
            return Ok(()); // Authenticated exact anchor genuinely predates this origin.
        };
        if origin != &request.origin {
            return Err(invalid("GC2 confirmer anchor contains another immutable origin"));
        }
        let item = CountedWork {
            work: work.work, attempt: work.receipt.attempt,
            certificate: work.receipt.certificate, anchor: anchor_link.block(),
            weight_le: work.receipt.weight_le,
        };
        if self.counted.len()==self.maximum_hints && !self.counted.iter().any(|r|r.work==item.work || r.attempt==item.attempt) {
            replace_if_stronger(&mut self.counted,&mut self.total,&mut self.depth,self.required_depth,item)?;
        }else{
            add_unique_positive(&mut self.counted,self.maximum_hints,self.own_work,&mut self.total,&mut self.depth,item)?;
        }
        Ok(())
    }

    pub fn finish(self,request:&Gc2ConfirmationRequestV1<'_>) -> Gc2ConfirmationOutcomeV1 {
        if self.threshold_satisfied() {
            Gc2ConfirmationOutcomeV1::Satisfied(Gc2ConfirmedDescendantsV1 { witness: self })
        } else {
            Gc2ConfirmationOutcomeV1::Progress(request.search.update(request.after,self.counted.iter().map(|r|r.work).collect()))
        }
    }
}

/// With a full signed storage allowance, prefer a new distinct anchor up to
/// the required depth, then total weight. Stable input order breaks equal ties.
fn replace_if_stronger(counted:&mut [CountedWork],total:&mut Uint512,depth:&mut u32,required:u32,item:CountedWork)->io::Result<()>{
    let weight=Uint512::from_le_bytes(item.weight_le);
    if weight==Uint512::ZERO{return Ok(())}
    let existing=counted.iter().any(|r|r.anchor==item.anchor);
    let mut best=((*depth).min(required),*total);
    let mut choice=None;
    for (i,old) in counted.iter().enumerate(){
        let loses=old.anchor!=item.anchor && !counted.iter().enumerate().any(|(j,r)|j!=i && r.anchor==old.anchor);
        let adds=!existing && old.anchor!=item.anchor;
        let d=depth.checked_sub(u32::from(loses)).and_then(|n|n.checked_add(u32::from(adds)))
            .ok_or_else(||invalid("invalid GC2 anchor replacement"))?;
        let old_weight=Uint512::from_le_bytes(old.weight_le);
        if old_weight>*total{return Err(invalid("invalid GC2 saved weight"))}
        let (sum,overflow)=(*total-old_weight).overflowing_add(weight);
        if overflow{return Err(invalid("GC2 descendant work overflow"))}
        let rank=(d.min(required),sum);
        if rank>best{best=rank;choice=Some((i,d,sum));}
    }
    if let Some((i,d,sum))=choice{counted[i]=item;*depth=d;*total=sum;}
    Ok(())
}

fn already_counted(retained: &[Hash64], counted: &[CountedWork], work: Hash64) -> bool {
    // Preserve the earlier unmetered walk, including historical replay.
    crate::pq_accounts::auth_limits::rechecks::in_operation()
        && retained.binary_search(&work).is_ok()
        && counted.iter().any(|row| row.work == work)
}

fn add_unique_positive(
    counted: &mut Vec<CountedWork>, maximum: usize, own_work: Hash64,
    total: &mut Uint512, depth: &mut u32, item: CountedWork,
) -> io::Result<bool> {
    if item.work == own_work { return Ok(false) }
    if let Some(previous) = counted.iter().find(|previous| previous.work == item.work || previous.attempt == item.attempt) {
        return if *previous == item { Ok(false) } else { Err(invalid("conflicting GC2 WorkKey or AttemptContextKey")) };
    }
    let weight = Uint512::from_le_bytes(item.weight_le);
    if weight == Uint512::ZERO { return Ok(false) }
    if counted.len() >= maximum { return Err(invalid("GC2 witness exceeds deterministic discovery extent")); }
    let (next, overflow) = total.overflowing_add(weight);
    if overflow { return Err(invalid("GC2 descendant work overflow")); }
    let new_anchor = !counted.iter().any(|previous| previous.anchor == item.anchor);
    let next_depth = depth.checked_add(u32::from(new_anchor))
        .ok_or_else(|| invalid("GC2 descendant anchor depth overflow"))?;
    counted.push(item);
    *total = next;
    *depth = next_depth;
    Ok(true)
}

pub enum Gc2ConfirmationOutcomeV1 {
    Progress(Gc2Search),
    Pending(Gc2ConfirmationPendingV1),
    Satisfied(Gc2ConfirmedDescendantsV1),
}

/// No deserialization, public constructor, public fields or maturity writer.
/// This capability can satisfy only ONE conjunct of the common evaluator.
pub struct Gc2ConfirmedDescendantsV1 { witness: Gc2ConfirmationWitnessV1 }
impl Gc2ConfirmedDescendantsV1 {
    pub(super) fn evidence(&self) -> super::gc2_settlement::ConfirmationEvidence {
        let binding = self.witness.binding;
        super::gc2_settlement::ConfirmationEvidence {
            profile: binding.profile, own_work: self.witness.own_work,
            own_certificate: self.witness.own_certificate, selected_parent: binding.selected_parent,
            parent_root: binding.parent_inner_root, before_release_root: binding.pre_maturity_inner_root,
            total: self.witness.total.to_le_bytes(), depth: self.witness.depth,
            confirmations: self.witness.counted.iter().map(|item| item.work).collect(),
        }
    }
    pub(super) fn item_count(&self) -> usize { self.witness.counted.len() }
    pub fn lower_bound(&self) -> ([u8; 64], u32) {
        (self.witness.total.to_le_bytes(), self.witness.depth)
    }
    pub(in crate::palw_state_v2) fn check_candidate(
        &self, parent: &PalwChainStateV2, current: &PalwChainStateV2, claim: Hash64,
    ) -> io::Result<()> {
        let binding = self.witness.binding;
        if binding.purpose != ConfirmationPurpose::MonetaryRelease || binding.claim != claim
            || parent.last_point().map(|point| point.block) != Some(binding.selected_parent)
            || parent.state_root() != binding.parent_inner_root
            || current.last_point().map(|point| (point.block, point.daa_score))
                != Some((binding.candidate, binding.candidate_daa))
            || current.state_root() != binding.pre_maturity_inner_root
        {
            return Err(invalid("GC2 confirmation reused against another candidate/root"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }
    fn item(work: u64, attempt: u64, anchor: u64, weight: u64) -> CountedWork {
        CountedWork { work: h(work), attempt: h(attempt), certificate: h(work + 100),
            anchor: h(anchor), weight_le: Uint512::from(weight).to_le_bytes() }
    }
    #[test]
    fn overlapping_page_reuses_only_a_still_counted_positive_work_key() {
        let mut rows = vec![item(1,11,80,8), item(2,12,80,3)];
        let (mut total, mut depth) = (Uint512::from(11u64), 1);
        use crate::pq_accounts::auth_limits::{Block, with_source_preparation};
        let mut retained = [h(1), h(2), h(12)];
        retained.sort_unstable();
        assert!(!already_counted(&retained, &rows, h(2)));
        with_source_preparation(Some(&mut Block::default()), || {
            assert!(already_counted(&retained, &rows, h(2)));
            assert!(!already_counted(&retained, &rows, h(12)));
            replace_if_stronger(&mut rows, &mut total, &mut depth, 2, item(3,13,81,1)).unwrap();
            assert!(!already_counted(&retained, &rows, h(2)));
            assert!(already_counted(&retained, &rows, h(1)));
            assert!(!already_counted(&retained, &rows, h(3)));
        }).unwrap();
    }

    #[test]
    fn positive_witness_excludes_own_and_counts_unique_work_and_anchor() {
        let mut rows = Vec::with_capacity(4);
        let (mut sum, mut depth) = (Uint512::ZERO, 0);
        let a = item(2, 20, 1000, 7);
        assert!(!add_unique_positive(&mut rows, 4, h(1), &mut sum, &mut depth, item(1, 10, 999, 99)).unwrap());
        assert!(add_unique_positive(&mut rows, 4, h(1), &mut sum, &mut depth, a).unwrap());
        assert!(!add_unique_positive(&mut rows, 4, h(1), &mut sum, &mut depth, a).unwrap());
        add_unique_positive(&mut rows, 4, h(1), &mut sum, &mut depth, item(3, 30, 1000, 5)).unwrap();
        assert_eq!((sum, depth), (Uint512::from(12u64), 1));
        add_unique_positive(&mut rows, 4, h(1), &mut sum, &mut depth, item(4, 40, 1001, 3)).unwrap();
        assert_eq!((sum, depth), (Uint512::from(15u64), 2));
    }
    #[test]
    fn full_original_allowance_keeps_heavier_work_and_required_distinct_anchors() {
        let mut rows=vec![item(1,11,80,8),item(2,12,80,3)];
        let(mut total,mut depth)=(Uint512::from(11u64),1);
        replace_if_stronger(&mut rows,&mut total,&mut depth,2,item(3,13,81,1)).unwrap();
        assert_eq!((total,depth),(Uint512::from(9u64),2));
        replace_if_stronger(&mut rows,&mut total,&mut depth,2,item(4,14,80,30)).unwrap();
        assert_eq!((total,depth),(Uint512::from(31u64),2));
        replace_if_stronger(&mut rows,&mut total,&mut depth,2,item(5,15,80,12)).unwrap();
        assert_eq!((total,depth),(Uint512::from(31u64),2));
    }
    #[test]
    fn conflicting_attempt_and_work_overflow_leave_witness_unchanged() {
        let mut rows = Vec::with_capacity(3);
        let (mut sum, mut depth) = (Uint512::ZERO, 0);
        add_unique_positive(&mut rows, 3, h(1), &mut sum, &mut depth, item(2, 20, 1000, 7)).unwrap();
        let before = (rows.clone(), sum, depth);
        assert_eq!(add_unique_positive(&mut rows, 3, h(1), &mut sum, &mut depth, item(3, 20, 1001, 5))
            .unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!((rows.clone(), sum, depth), before);
        let mut huge = item(4, 40, 1001, 1);
        huge.weight_le = [255; 64];
        assert!(add_unique_positive(&mut rows, 3, h(1), &mut sum, &mut depth, huge).is_err());
        assert_eq!((rows, sum, depth), before);
    }
}
