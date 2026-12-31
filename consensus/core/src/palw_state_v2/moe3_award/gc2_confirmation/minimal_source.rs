//! Funding-free economic confirmation rooted in the actual selected Final.
//! The original GC2 positive-work proof is shared with legacy maturity; only
//! its immutable origin and insertion point have a new, explicit version.
use super::*;
use crate::{
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1},
    palw_state_v2::court6h::VerifiedMinimalFinalV1,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::sync::Arc;

fn profile_limits(m: &IsolatedGc2Manifest) -> io::Result<(usize, usize)> {
    m.validate().map_err(|_| invalid("invalid minimal confirmation profile"))?;
    if m.version != 2 {
        return Err(invalid("minimal source confirmation requires the adopted V2 GC2 contract"));
    }
    let l = m.maturity.ok_or_else(|| invalid("minimal issuance requires explicitly adopted maturity bounds"))?;
    let progress = usize::try_from(l.max_progress_bytes).map_err(|_| invalid("confirmation progress bound exceeds host"))?;
    let custody = usize::try_from(l.max_custody_bytes).map_err(|_| invalid("confirmation custody bound exceeds host"))?;
    let capacity = Gc2Search::max_refs(progress, custody);
    if capacity < m.confirmation_depth as usize || capacity == 0 || u32::try_from(capacity).is_err() {
        return Err(invalid("original confirmation capacity cannot hold its bounded depth"));
    }
    Ok((capacity, custody))
}
/// Uses the same native witness and fixed-slot limits as actual source proof
/// construction. A later maturity cut cannot leave newly admitted Jobs without
/// the source-before-issuance confirmation contract they signed.
pub fn validate_minimal_source_activation_v1(m: &IsolatedGc2Manifest, activation_daa: u64) -> io::Result<()> {
    profile_limits(m)?;
    if m.activation_daa > activation_daa || m.maturity.is_none_or(|l| l.from_daa > activation_daa) {
        return Err(invalid("minimal source confirmation is not active at Job profile activation"));
    }
    Ok(())
}
fn limits(state: &PalwChainStateV2) -> io::Result<(IsolatedGc2Manifest, usize, usize)> {
    let m = state.gc2_protocol_manifest()?.ok_or_else(|| invalid("minimal confirmation lacks original GC2 profile"))?;
    let (capacity, custody) = profile_limits(&m)?;
    Ok((m, capacity, custody))
}

/// A persisted, fixed-width slot. The Job reserves the full original profile
/// capacity before service; unused references remain zero. Decoding is never
/// sufficient authority to issue money: only the sealed proof can fill it.
#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct MinimalSourceConfirmationV1 {
    version: u16,
    profile: Hash64,
    claim: Hash64,
    final_id: Hash64,
    final_block: Hash64,
    final_subject: Hash64,
    own_work: Hash64,
    own_certificate: Hash64,
    selected_parent: Hash64,
    parent_root: Hash64,
    issuance_daa: u64,
    total: [u8; 64],
    depth: u32,
    count: u32,
    confirmations: Vec<Hash64>,
}
impl MinimalSourceConfirmationV1 {
    pub fn placeholder(state: &PalwChainStateV2) -> io::Result<Self> {
        let (m, capacity, _) = limits(state)?;
        let mut confirmations = exact_vec(capacity)?;
        confirmations.resize(capacity, Hash64::default());
        Ok(Self {
            version: 0,
            profile: m.contract_id().map_err(|_| invalid("invalid GC2 profile"))?,
            claim: Hash64::default(),
            final_id: Hash64::default(),
            final_block: Hash64::default(),
            final_subject: Hash64::default(),
            own_work: Hash64::default(),
            own_certificate: Hash64::default(),
            selected_parent: Hash64::default(),
            parent_root: Hash64::default(),
            issuance_daa: 0,
            total: [0; 64],
            depth: 0,
            count: 0,
            confirmations,
        })
    }
    pub fn is_placeholder(&self) -> bool {
        self.version == 0
            && self.profile != Hash64::default()
            && !self.confirmations.is_empty()
            && [
                self.claim,
                self.final_id,
                self.final_block,
                self.final_subject,
                self.own_work,
                self.own_certificate,
                self.selected_parent,
                self.parent_root,
            ]
            .iter()
            .all(|h| *h == Hash64::default())
            && self.issuance_daa == 0
            && self.total == [0; 64]
            && self.depth == 0
            && self.count == 0
            && self.confirmations.iter().all(|h| *h == Hash64::default())
    }
    pub fn capacity(&self) -> usize {
        self.confirmations.len()
    }
    pub(crate) fn issuance_daa(&self) -> u64 {
        self.issuance_daa
    }
    pub fn check_retained(&self, state: &PalwChainStateV2, claim: Hash64, source: Hash64) -> io::Result<()> {
        if state.last_point().is_none_or(|p| self.issuance_daa > p.daa_score) {
            return Err(invalid("retained source confirmation precedes its actual accepting DAA"));
        }
        self.check_contents(state, claim, source)
    }
    /// A bounded display, available only after the retained native proof passes.
    /// Private proof fields remain private; no serde or authority constructor is added.
    pub(crate) fn checked_observation(
        &self,
        state: &PalwChainStateV2,
        claim: Hash64,
        source: Hash64,
        max_refs: u32,
    ) -> io::Result<serde_json::Value> {
        if max_refs == 0 || max_refs > 64 || self.count > max_refs {
            return Err(invalid("retained confirmation exceeds observation extent"));
        }
        self.check_retained(state, claim, source)?;
        let mut confirmations = Vec::with_capacity(self.count as usize);
        for &work in &self.confirmations[..self.count as usize] {
            let route = state.kernel_route.as_ref().ok_or_else(|| invalid("retained observation has no native route"))?;
            let (r, accepted) = crate::palw_state_v2::gc2_certification::work_with_point(route, work)?
                .ok_or_else(|| invalid("retained observation lost certified Work"))?;
            let original =
                state.gc2_original_source(r.original)?.ok_or_else(|| invalid("retained observation lost the confirming Original"))?;
            confirmations.push(serde_json::json!({"work":work,"original":r.original,"originalBlock":original.original_block,
                "attempt":r.attempt,"selection":r.selection,"certificate":r.certificate,
                "acceptedBlock":accepted.map(|p|p.0),"acceptedDaa":accepted.map(|p|p.1.to_string()),
                "executionAnchor":r.execution_anchor,"weightLittleEndianHex":Hash64::from_bytes(r.weight_le).to_string()}));
        }
        Ok(serde_json::json!({"version":1,"profile":self.profile,"claim":self.claim,
            "finalId":self.final_id,"finalBlock":self.final_block,"finalSubject":self.final_subject,
            "ownWork":self.own_work,"ownCertificate":self.own_certificate,
            "selectedParent":self.selected_parent,"parentRoot":self.parent_root,"issuanceDaa":self.issuance_daa.to_string(),
            "totalWorkLittleEndianHex":Hash64::from_bytes(self.total).to_string(),"depth":self.depth,
            "count":self.count,"confirmations":confirmations,"complete":true}))
    }
    fn check_contents(&self, state: &PalwChainStateV2, claim: Hash64, source: Hash64) -> io::Result<()> {
        let (manifest, capacity, _) = limits(state)?;
        let profile = manifest.contract_id().map_err(|_| invalid("invalid GC2 confirmation identity"))?;
        let count = usize::try_from(self.count).map_err(|_| invalid("invalid confirmation count"))?;
        if self.version != 1
            || self.profile != profile
            || self.claim != claim
            || self.selected_parent != source
            || self.confirmations.len() != capacity
            || count == 0
            || count > capacity
            || [
                self.final_id,
                self.final_block,
                self.final_subject,
                self.own_work,
                self.own_certificate,
                self.selected_parent,
                self.parent_root,
            ]
            .contains(&Hash64::default())
            || self.confirmations[count..].iter().any(|h| *h != Hash64::default())
        {
            return Err(invalid("retained minimal source confirmation changes its fixed owner or extent"));
        }
        let original = state.gc2_original_source(claim)?.ok_or_else(|| invalid("missing confirmation Original"))?;
        original.check_manifest(&manifest)?;
        let finality = state.minimal_native_final_receipt(claim)?.ok_or_else(|| invalid("missing actual confirmation Final"))?;
        let own = state.gc2_selected_certification_receipt(self.own_work)?.ok_or_else(|| invalid("missing own confirmed Work"))?;
        if original.subject.work_key != self.own_work
            || original.subject.attempt != own.attempt
            || own.original != claim
            || own.certificate != self.own_certificate
            || own.execution_anchor != original.work.execution_anchor
            || finality.id() != self.final_id
            || finality.block() != self.final_block
            || finality.subject() != self.final_subject
            || finality.work() != self.own_work
        {
            return Err(invalid("minimal source confirmation changes its original Final or own Work"));
        }
        let final_daa = state
            .fow1_public_final_receipt(&finality.subject().as_bytes())
            .ok_or_else(|| invalid("retained minimal confirmation lost public Final"))?
            .final_daa;
        if self.issuance_daa < final_daa {
            return Err(invalid("minimal issuance precedes its real Final"));
        }
        let memory =
            count.checked_mul(2 * std::mem::size_of::<Hash64>()).ok_or_else(|| pending("retained confirmation workspace overflow"))?;
        let workspace = reserve_native_pending_requests_v1(memory as u64).map_err(|e| pending(e.to_string()))?;
        let mut total = Uint512::ZERO;
        let mut anchors = exact_vec(count)?;
        let mut attempts = exact_vec(count)?;
        if let Some(owner) = &workspace {
            owner.materialized_v1()
        }
        for (i, &work) in self.confirmations[..count].iter().enumerate() {
            if work == Hash64::default() || work == self.own_work || self.confirmations[..i].contains(&work) {
                return Err(invalid("minimal confirmation repeats a Work or counts its own origin"));
            }
            let receipt = state
                .gc2_selected_certification_receipt(work)?
                .ok_or_else(|| invalid("retained confirmer is not native certified Work"))?;
            let source = state
                .gc2_original_source(receipt.original)?
                .ok_or_else(|| invalid("retained confirmer lacks original execution context"))?;
            source.check_manifest(&manifest)?;
            if source.subject.work_key != work
                || source.subject.attempt != receipt.attempt
                || source.work.execution_anchor != receipt.execution_anchor
                || attempts.contains(&receipt.attempt)
            {
                return Err(invalid("minimal confirmation changes its full-width Work, Attempt or anchor"));
            }
            let weight = Uint512::from_le_bytes(receipt.weight_le);
            let (next, overflow) = total.overflowing_add(weight);
            if weight == Uint512::ZERO || overflow {
                return Err(invalid("minimal confirmation has zero or overflowing Work"));
            }
            total = next;
            attempts.push(receipt.attempt);
            if !anchors.contains(&receipt.execution_anchor) {
                anchors.push(receipt.execution_anchor);
            }
        }
        if total.to_le_bytes() != self.total
            || total < Uint512::from_le_bytes(manifest.confirmation_work_le)
            || anchors.len() != self.depth as usize
            || self.depth < manifest.confirmation_depth
        {
            return Err(invalid("minimal confirmation does not satisfy original positive Work and distinct anchor depth"));
        }
        Ok(())
    }
}
crate::palw_native_resource_v1::native_struct!(MinimalSourceConfirmationV1;
    version,profile,claim,final_id,final_block,final_subject,own_work,own_certificate,selected_parent,parent_root,
    issuance_daa,total,depth,count,confirmations);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalSourceConfirmationV1;
    u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,u64,[u8;64],u32,u32,Vec<Hash64>);

struct SourceBasis {
    source: OriginalSource,
    own: SelectedCertificationReceipt,
    finality: VerifiedMinimalFinalV1,
}
fn source_basis(
    state: &PalwChainStateV2,
    reference: &Moe2AwardReference,
    daa: u64,
    manifest: &IsolatedGc2Manifest,
) -> io::Result<Option<SourceBasis>> {
    let claim = reference.claim;
    let source = state.gc2_original_source(claim)?.ok_or_else(|| invalid("minimal confirmation lacks Original"))?;
    source.check_manifest(manifest)?;
    if source.work.execution_anchor != reference.close
        || source.work.exec_slot != reference.slot
        || source.reservation != reference.reservation
        || crate::palw_gc2::container_attempt_label(source.subject.attempt) != reference.attempt
    {
        return Err(invalid("minimal source reference changes the original signed execution"));
    }
    let point = state.last_point().ok_or_else(|| invalid("minimal confirmation lacks selected point"))?;
    let rules = manifest.maturity.ok_or_else(|| invalid("minimal confirmation lacks maturity adoption"))?;
    if daa < point.daa_score || source.open_daa < rules.from_daa || daa < rules.from_daa {
        return Err(invalid("minimal source uses another acceptance clock or an older contract"));
    }
    if !crate::palw_gc2::registration::funds_court_fault(source.version)
        || state.gc2_consensus_fault_receipt(source.work.protocol_profile)?.is_some()
        || !state.fast_final_confirmation_allowed(claim)?
        || state.moe3_award_receipt(claim).is_some()
    {
        return Ok(None);
    }
    let Some(offer) = state.minimal_review_original_offer(claim)? else { return Ok(None) };
    if offer.offer.version != 2 || offer.offer.review.is_none() {
        return Ok(None);
    }
    if state.minimal_review_fee_finalization(offer.id())?.is_none() {
        return Ok(None);
    }
    let Some(finality) = state.minimal_native_final_receipt(claim)? else { return Ok(None) };
    let Some(own) = state.gc2_selected_certification_receipt(source.subject.work_key)? else { return Ok(None) };
    if own.original != claim || own.attempt != source.subject.attempt || own.execution_anchor != source.work.execution_anchor {
        return Err(invalid("minimal source own certificate differs from immutable Original"));
    }
    Ok(Some(SourceBasis { source, own, finality }))
}

/// The only source constructor is entered from the actual selected state.
/// An optional cursor is a local hint; every referenced Work and anchor is
/// proved again through the shared accepted-ancestry witness before success.
pub fn prepare_minimal_source_confirmation_v1<'a>(
    state: &'a PalwChainStateV2,
    reference: &Moe2AwardReference,
    daa: u64,
    previous: Option<&Gc2ConfirmationSearchV1>,
) -> io::Result<Gc2ConfirmationOpeningV1<'a>> {
    let Some(offer) = state.minimal_review_original_offer(reference.claim)? else { return Ok(Gc2ConfirmationOpeningV1::Legacy) };
    if offer.offer.version != 2 || offer.offer.review.is_none() {
        return Ok(Gc2ConfirmationOpeningV1::Legacy);
    }
    let (manifest, capacity, max_award_bytes) = limits(state)?;
    let fixed = capacity
        .checked_mul(4 * std::mem::size_of::<Hash64>())
        .and_then(|n| n.checked_add(crate::palw_state_v2::gc2_original_receipt::MAX_AUTHORIZATION_READ_BYTES))
        .and_then(|n| n.checked_add(std::mem::size_of::<Gc2ConfirmationRequestV1<'_>>()))
        .ok_or_else(|| pending("minimal confirmation workspace overflow"))?;
    let workspace = reserve_native_pending_requests_v1(fixed as u64).map_err(|e| pending(e.to_string()))?;
    let Some(basis) = source_basis(state, reference, daa, &manifest)? else {
        return Ok(Gc2ConfirmationOpeningV1::Pending(Gc2ConfirmationPendingV1::ContractOrFault));
    };
    let profile = manifest.contract_id().map_err(|_| invalid("invalid minimal confirmation profile"))?;
    let point = *state.last_point().ok_or_else(|| invalid("missing selected source state"))?;
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing selected source route"))?;
    let search = match previous {
        Some(s) => {
            s.scoped(basis.finality.block(), profile, capacity)?;
            s.clone()
        }
        None => Gc2Search::new(basis.finality.block(), profile),
    };
    let (page, after) = search.page(route, capacity.min(manifest.history.max_parent_reads as usize))?;
    if let Some(owner) = &workspace {
        owner.materialized_v1()
    }
    Ok(Gc2ConfirmationOpeningV1::Prepared(Gc2ConfirmationRequestV1 {
        current: state,
        binding: Binding {
            purpose: ConfirmationPurpose::MinimalSource,
            profile,
            claim: reference.claim,
            selected_parent: point.block,
            parent_inner_root: state.state_root(),
            candidate: point.block,
            candidate_daa: daa,
            pre_maturity_inner_root: state.state_root(),
        },
        manifest,
        source: basis.source,
        own: basis.own,
        origin: ConfirmationOrigin::MinimalFinal(basis.finality),
        search,
        page,
        after,
        capacity,
        max_award_bytes,
        _read_workspace: workspace,
    }))
}

struct ProofOwner {
    confirmation: MinimalSourceConfirmationV1,
    _workspace: Option<NativeDemandLeaseV1>,
}
impl NativeHeapV1 for ProofOwner {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        self.confirmation.native_heap_v1(path)
    }
}
/// Sealed positive witness for one source parent/root, original Final and
/// accepting DAA. Clones share the owned bounded evidence; there is no decoder.
#[derive(Clone)]
pub struct MinimalRewardSourceProofV1 {
    owner: Arc<ProofOwner>,
}
impl NativeHeapV1 for MinimalRewardSourceProofV1 {
    fn native_heap_v1(&self, path: &str) -> NativeCoverageV1 {
        self.owner.native_heap_v1(path)
    }
}
impl MinimalRewardSourceProofV1 {
    pub fn issuance_daa(&self) -> u64 {
        self.owner.confirmation.issuance_daa
    }
    pub fn confirmation(&self) -> &MinimalSourceConfirmationV1 {
        &self.owner.confirmation
    }
    pub fn check_source(&self, parent: &PalwChainStateV2, reference: &Moe2AwardReference, daa: u64) -> io::Result<()> {
        let c = &self.owner.confirmation;
        if c.claim != reference.claim
            || c.issuance_daa != daa
            || c.parent_root != parent.state_root()
            || parent.last_point().map(|p| p.block) != Some(c.selected_parent)
        {
            return Err(invalid("minimal source proof reused against another selected parent/root or DAA"));
        }
        let (manifest, _, _) = limits(parent)?;
        let basis = source_basis(parent, reference, daa, &manifest)?
            .ok_or_else(|| invalid("minimal source no longer satisfies its original conditions"))?;
        if basis.finality.id() != c.final_id || basis.own.certificate != c.own_certificate {
            return Err(invalid("minimal source proof changes its actual Final or Court-confirmed Work"));
        }
        c.check_contents(parent, reference.claim, c.selected_parent)
    }
}
impl Gc2ConfirmedDescendantsV1 {
    pub fn into_minimal_source_proof(self, request: &Gc2ConfirmationRequestV1<'_>) -> io::Result<MinimalRewardSourceProofV1> {
        if self.witness.binding != request.binding
            || request.binding.purpose != ConfirmationPurpose::MinimalSource
            || !self.witness.threshold_satisfied()
        {
            return Err(invalid("non-source witness cannot authorize minimal issuance"));
        }
        let ConfirmationOrigin::MinimalFinal(finality) = &request.origin else {
            return Err(invalid("minimal issuance lacks native Final origin"));
        };
        let memory = request
            .capacity
            .checked_mul(std::mem::size_of::<Hash64>())
            .and_then(|n| n.checked_add(std::mem::size_of::<ProofOwner>() + 4 * std::mem::size_of::<usize>()))
            .ok_or_else(|| pending("minimal source proof allocation overflow"))?;
        let workspace = reserve_native_pending_requests_v1(memory as u64).map_err(|e| pending(e.to_string()))?;
        let mut confirmation = MinimalSourceConfirmationV1::placeholder(request.current)?;
        confirmation.version = 1;
        confirmation.claim = request.claim();
        confirmation.final_id = finality.id();
        confirmation.final_block = finality.block();
        confirmation.final_subject = finality.subject();
        confirmation.own_work = request.source.subject.work_key;
        confirmation.own_certificate = request.own.certificate;
        confirmation.selected_parent = request.binding.selected_parent;
        confirmation.parent_root = request.binding.parent_inner_root;
        confirmation.issuance_daa = request.binding.candidate_daa;
        confirmation.total = self.witness.total.to_le_bytes();
        confirmation.depth = self.witness.depth;
        confirmation.count = self.witness.counted.len().try_into().map_err(|_| invalid("confirmation count overflow"))?;
        for (slot, item) in confirmation.confirmations.iter_mut().zip(&self.witness.counted) {
            *slot = item.work;
        }
        let owner = Arc::new(ProofOwner { confirmation, _workspace: workspace });
        if let Some(lease) = &owner._workspace {
            lease.materialized_v1()
        }
        Ok(MinimalRewardSourceProofV1 { owner })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn empty(capacity: usize) -> MinimalSourceConfirmationV1 {
        MinimalSourceConfirmationV1 {
            version: 0,
            profile: h(1),
            claim: Hash64::default(),
            final_id: Hash64::default(),
            final_block: Hash64::default(),
            final_subject: Hash64::default(),
            own_work: Hash64::default(),
            own_certificate: Hash64::default(),
            selected_parent: Hash64::default(),
            parent_root: Hash64::default(),
            issuance_daa: 0,
            total: [0; 64],
            depth: 0,
            count: 0,
            confirmations: vec![Hash64::default(); capacity],
        }
    }
    #[test]
    fn preallocated_confirmation_slot_never_grows_when_filled_or_accepts_truncated_vectors() {
        let blank = empty(3);
        assert!(blank.is_placeholder());
        let before = borsh::to_vec(&blank).unwrap();
        let mut filled = blank.clone();
        filled.version = 1;
        filled.claim = h(2);
        filled.final_id = h(3);
        filled.final_block = h(4);
        filled.final_subject = h(5);
        filled.own_work = h(6);
        filled.own_certificate = h(7);
        filled.selected_parent = h(8);
        filled.parent_root = h(9);
        filled.issuance_daa = 10;
        filled.total = Uint512::from(12u64).to_le_bytes();
        filled.depth = 2;
        filled.count = 2;
        filled.confirmations[..2].copy_from_slice(&[h(11), h(12)]);
        let bytes = borsh::to_vec(&filled).unwrap();
        assert_eq!(before.len(), bytes.len());
        let mut reader = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
        MinimalSourceConfirmationV1::scan_native_wire_v1(&mut reader).unwrap();
        assert_eq!(reader.remaining(), 0);
        // A decoded shape does not produce the sealed source proof and cannot
        // become native confirmation without its real Original/Final/receipts.
        assert!(filled.check_retained(&PalwChainStateV2::genesis(), h(2), h(8)).is_err());
        let mut oversized = bytes;
        let offset = oversized.len() - 3 * 64 - 4;
        oversized[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut reader = NativeWireReaderV1::new(oversized.as_slice(), oversized.len() as u64);
        assert!(MinimalSourceConfirmationV1::scan_native_wire_v1(&mut reader).is_err());
        for index in 0..3 {
            let mut changed = blank.clone();
            changed.confirmations[index] = h(20 + index as u64);
            assert!(!changed.is_placeholder());
        }
        let mut changed = blank;
        changed.count = 1;
        assert!(!changed.is_placeholder());
    }
    #[test]
    fn native_profile_rejects_missing_late_or_undersized_confirmation_policy() {
        let profile = crate::palw_gc2::profile::fixture_profile_p2(h(30));
        let mut m = *profile.manifest();
        assert!(validate_minimal_source_activation_v1(&m, 25).is_err());
        m.maturity = Some(crate::palw_gc2::profile::MaturityRules {
            from_daa: 21,
            max_original_depth: 1,
            max_custody_bytes: 5921,
            max_progress_bytes: 366,
        });
        validate_minimal_source_activation_v1(&m, 25).unwrap();
        assert!(validate_minimal_source_activation_v1(&m, 20).is_err());
        let (capacity, _) = profile_limits(&m).unwrap();
        let mut short = m;
        short.confirmation_depth = u32::try_from(capacity + 1).unwrap();
        assert!(validate_minimal_source_activation_v1(&short, 25).is_err());
        let mut legacy = m;
        legacy.version = 1;
        assert!(validate_minimal_source_activation_v1(&legacy, 25).is_err());
        let mut disabled = m;
        disabled.maturity = None;
        assert!(validate_minimal_source_activation_v1(&disabled, 25).is_err());
    }
    #[test]
    fn resident_confirmation_display_never_promotes_a_placeholder_or_unowned_decoded_row() {
        let state = PalwChainStateV2::genesis();
        let blank = empty(2);
        assert!(blank.checked_observation(&state, h(2), h(8), 2).is_err());
        for limit in [0, 65] {
            assert!(blank.checked_observation(&state, h(2), h(8), limit).is_err());
        }
        let mut decoded = blank;
        decoded.version = 1;
        decoded.claim = h(2);
        decoded.selected_parent = h(8);
        decoded.count = 2;
        decoded.confirmations.copy_from_slice(&[h(11), h(12)]);
        assert!(decoded.checked_observation(&state, h(2), h(8), 1).is_err());
        assert!(decoded.checked_observation(&state, h(2), h(8), 2).is_err());
        assert!(state.minimal_source_confirmation_observation(h(2), 2).unwrap().is_none());
    }
    #[test]
    fn unadopted_profile_cannot_supply_implicit_confirmation_capacity() {
        assert!(MinimalSourceConfirmationV1::placeholder(&PalwChainStateV2::genesis()).is_err());
    }
}
