//! Native first-Original input. Public proposal bytes never enter authentication.
mod paid_close;
use super::*;
use std::io;
use kaspa_consensus_core::palw_gc2::header::Gc2AcceptedLink;
use kaspa_consensus_core::{
    block::Block,
    palw_gc2::{
        anchor::AnchoredWorkContext,
        original::{VerifiedOriginalInput, VerifiedOriginalPacket},
        profile::Gc2Profile,
        runtime::{DerivedInput, Runtime, WorkProposalV1, reserve_input_workspace},
    },
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_native_resource_v1::{NativeCoverageV1, NativeChainStateV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        exec_registration::{ExecRegistration, ExecRegistrationProfile},
        qf1_original_carrier::Qf1OriginalCarrier, verify_accepted_body,
    },
    palw_tir_class_v1::{PALW_TIR_CLASS_VERSION_V1, PalwTirClassV1},
};

#[derive(Debug)]
pub(crate) enum Gc2OriginalInputFaultV1 {
    Invalid(&'static str),
    Pending(NativeCoverageV1),
}
impl Gc2OriginalInputFaultV1 {
    fn pending(why: impl AsRef<str>) -> Self {
        Self::Pending(NativeCoverageV1::unsupported::<VirtualStateProcessor>("GC2 Original input", why.as_ref()))
    }
    fn runtime(error: kaspa_consensus_core::palw_gc2::runtime::RuntimeError, why: &'static str) -> Self {
        match error {
            kaspa_consensus_core::palw_gc2::runtime::RuntimeError::Capacity => Self::pending("GC2 runtime allocation unavailable"),
            _ => Self::Invalid(why),
        }
    }
}
impl std::fmt::Display for Gc2OriginalInputFaultV1 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { Self::Invalid(why) => write!(f, "invalid GC2 Original: {why}"), Self::Pending(why) => write!(f, "{why}") }
    }
}
impl std::error::Error for Gc2OriginalInputFaultV1 {}
impl From<Gc2OriginalInputFaultV1> for io::Error {
    fn from(error: Gc2OriginalInputFaultV1) -> Self {
        match error {
            Gc2OriginalInputFaultV1::Pending(why) => Self::new(io::ErrorKind::WouldBlock, why.to_string()),
            Gc2OriginalInputFaultV1::Invalid(why) => Self::new(io::ErrorKind::InvalidData, why),
        }
    }
}

enum ProposalLocation {
    Minimal { offer: Hash64 },
    Registered { state_point: Hash64, close: Hash64, slot: u64, reservation: Hash64 },
}

type InputResult<T> = Result<T, Gc2OriginalInputFaultV1>;

// Warmed without a virtual-store guard. Arc native owners keep historical
// states reserved; lookup during selection neither restores state nor reads a tip.
pub(super) struct Gc2OriginalContextCacheV1 {
    selected_parent: BlockHash,
    entries: Vec<Gc2OriginalContextV1>,
    _owner: Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>,
}
struct Gc2OriginalContextV1 {
    close: Hash64, slot: u64, reservation: Hash64,
    anchor: AnchoredWorkContext, post_close: Arc<NativeChainStateV1>,
}
impl Gc2OriginalContextCacheV1 {
    pub(super) fn selected_parent(&self) -> BlockHash { self.selected_parent }
}

impl VirtualStateProcessor {
    pub(super) fn gc2_warm_original_contexts_v1<'a>(
        &self, parent: &PalwChainStateV2, selected_parent: BlockHash,
        rows: impl IntoIterator<Item = &'a kaspa_consensus_core::tx::Transaction>,
    ) -> Result<Gc2OriginalContextCacheV1, NativeCoverageV1> {
        use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource;
        use kaspa_consensus_core::palw_tb1::qf1_original_carrier::template_packet::{MAX_ROWS_PER_ROLE, original_template_role, OriginalTemplateRole};
        let bytes = (MAX_ROWS_PER_ROLE as u64).checked_mul(std::mem::size_of::<Gc2OriginalContextV1>() as u64)
            .ok_or_else(|| NativeCoverageV1::overflow::<Gc2OriginalContextV1>("GC2 original context cache"))?;
        let owner = reserve_native_pending_requests_v1(bytes)?;
        let mut cache = Gc2OriginalContextCacheV1 { selected_parent, entries: Vec::with_capacity(MAX_ROWS_PER_ROLE), _owner: owner };
        if let Some(owner) = &cache._owner { owner.materialized_v1(); }
        let mut references = 0usize;
        for row in rows {
            if original_template_role(row) != Some(OriginalTemplateRole::Reference) { continue; }
            references += 1;
            if references > MAX_ROWS_PER_ROLE { cache.entries.clear(); break; }
            let Ok(source) = Moe2AwardSource::from_transactions([row]) else { continue };
            let reference = source.reference;
            if cache.entries.iter().any(|entry| (entry.close, entry.slot, entry.reservation) == (reference.close, reference.slot, reference.reservation)) { continue; }
            let Ok(close) = self.qf1_source_block_at(parent, reference.close) else { continue };
            let Ok((_, registration, _)) = parent.execution_registration(&close, reference.slot) else { continue };
            if registration.gc2_terms.is_none() { continue; }
            let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(registration.open_daa) else { continue };
            let Ok((anchor, post_close, _)) = self.gc2_original_anchor_v1(profile, selected_parent, &close, reference.slot, reference.reservation) else { continue };
            cache.entries.push(Gc2OriginalContextV1 { close: reference.close, slot: reference.slot, reservation: reference.reservation, anchor, post_close });
        }
        Ok(cache)
    }

    // Restore an actual accepted child of the exact close, along semantic history.
    fn gc2_original_anchor_v1(
        &self, profile: Gc2Profile, selected: BlockHash, close: &Block, slot: u64, reservation: Hash64,
    ) -> InputResult<(AnchoredWorkContext, Arc<NativeChainStateV1>, Hash64)> {
        self.gc2_anchor_from_links_v1(profile, selected, close, slot, reservation, |block| {
            self.gc2_accepted_link_at_v1(block).map_err(Gc2OriginalInputFaultV1::Pending)
        })
    }

    // Both callers retain the same bounded ancestry walk. Only local
    // proposal construction inspects payments on the accepted child.
    fn gc2_anchor_from_links_v1<E: From<Gc2OriginalInputFaultV1>>(
        &self, profile: Gc2Profile, selected: BlockHash, close: &Block, slot: u64, reservation: Hash64,
        mut read_link: impl FnMut(BlockHash) -> Result<Gc2AcceptedLink, E>,
    ) -> Result<(AnchoredWorkContext, Arc<NativeChainStateV1>, Hash64), E> {
        use Gc2OriginalInputFaultV1::{Invalid, Pending};
        verify_accepted_body(close, close.hash()).map_err(|_| Invalid("close body commitment differs"))?;
        let limit = profile.manifest().history.max_parent_reads;
        let bytes = u64::from(limit).checked_mul(btree_node_envelope_bytes_v1::<Hash64, ()>() as u64)
            .ok_or_else(|| Gc2OriginalInputFaultV1::pending("ancestor request overflow"))?;
        let walk_owner = reserve_native_pending_requests_v1(bytes).map_err(Pending)?;
        let mut visited = std::collections::BTreeSet::new();
        let mut current = selected;
        let mut accepted = None;
        for _ in 0..limit {
            if current == close.hash() || current == self.genesis.hash {
                return Err(Gc2OriginalInputFaultV1::pending("close has no selected accepted child yet").into());
            }
            if !visited.insert(current) { return Err(Gc2OriginalInputFaultV1::pending("semantic ancestry cycle").into()); }
            if let Some(owner) = &walk_owner { owner.materialized_v1(); }
            let link = read_link(current)?;
            if link.profile() != profile.id() { return Err(Invalid("accepted child profile differs").into()); }
            if link.parent() == close.hash() { accepted = Some(link); break; }
            if link.parent() == current || link.parent() == Hash64::default() {
                return Err(Gc2OriginalInputFaultV1::pending("invalid semantic predecessor").into());
            }
            current = link.parent();
        }
        let link = accepted.ok_or_else(|| Gc2OriginalInputFaultV1::pending("close exceeds the original bounded semantic history"))?;
        let post_close = self.palw_template_parent_checked_v1(close.hash())
            .map_err(|e| Gc2OriginalInputFaultV1::pending(format!("close post-state unavailable: {e:?}")))?;
        let anchor = AnchoredWorkContext::read(profile, &self.native_redemption_params_v33, &post_close, close, slot, reservation, &link)
            .map_err(|_| Invalid("close, signed slot, reservation and accepted child do not match"))?;
        Ok((anchor, post_close, link.block()))
    }

    // Lease declared first, dropped after every class, job Vec and full input.
    fn with_gc2_original_input_v1<T>(
        &self, parent: &PalwChainStateV2, selected_parent: BlockHash, close: &Block,
        reference: Moe2AwardReference, original: &Qf1OriginalCarrier<'_>, prepared: Option<&Gc2OriginalContextV1>,
        verify: impl FnOnce(Gc2Profile, &AnchoredWorkContext, &Runtime, &DerivedInput, &ExecRegistration<'_>, Hash64) -> Result<T, &'static str>,
    ) -> InputResult<T> {
        use Gc2OriginalInputFaultV1::{Invalid, Pending};
        if parent.last_point().map(|point| point.block) != Some(selected_parent) {
            return Err(Gc2OriginalInputFaultV1::pending("native parent is not the selected semantic point"));
        }
        let (_, registration, funding) = parent.execution_registration(close, reference.slot)
            .map_err(|_| Invalid("invalid accepted registration"))?;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(registration.open_daa)
            .ok_or(Invalid("no active isolated GC2 profile for original registration"))?;
        if registration.gc2_terms.is_none() || close.hash() != reference.close {
            return Err(Invalid("legacy or unrelated slot cannot use GC2 input"));
        }
        let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile
            else { return Err(Invalid("GC2 requires its registered decoder")); };
        let opening = original.gc2.as_ref().and_then(|annex| annex.job_tokens.as_ref())
            .ok_or(Invalid("first GC2 Original requires O2 prompt opening"))?;
        if opening.count() != registration.job_tokens { return Err(Invalid("prompt count differs from original registration")); }
        let (anchor, post_close) = match prepared {
            Some(entry) if (entry.close, entry.slot, entry.reservation) == (reference.close, reference.slot, reference.reservation) =>
                (entry.anchor, entry.post_close.clone()),
            Some(_) => return Err(Invalid("warmed GC2 context differs from exact slot")),
            None => { let (anchor, state, _) = self.gc2_original_anchor_v1(profile, selected_parent, close, reference.slot, reference.reservation)?; (anchor, state) }
        };
        let record = post_close.tir_class_v1(&registration.class_id).ok_or(Invalid("missing registered numerical program"))?;
        let (layout, base, frame) = kaspa_consensus_core::palw_qf1::hex64_input::certified_hex64_program(close, descriptor).map_err(Invalid)?;
        let fence = self.native_redemption_params_v33.palw_tir_v1_fence()
            .filter(|f| f.activation.is_active(registration.open_daa)).ok_or(Invalid("missing original TIR rules"))?;
        if record.prim_set_id != fence.prim_set_id || record.tokenizer_id != registration.tokenizer {
            return Err(Invalid("registered numerical rules or tokenizer differ"));
        }
        let input_owner = reserve_input_workspace(record.program.as_ref(), layout, registration.job_tokens).map_err(Pending)?;
        let class = PalwTirClassV1 {
            version: PALW_TIR_CLASS_VERSION_V1, program: record.program.as_ref().clone(),
            layout: borsh::from_slice(layout).map_err(|_| Invalid("invalid certified layout"))?, tokenizer_id: record.tokenizer_id,
        };
        if class.layout_digest() != record.layout_digest { return Err(Invalid("certified layout differs from original class")); }
        let runtime = Runtime::from_verified_registration(profile, &registration, &class, base, frame)
            .map_err(|error| Gc2OriginalInputFaultV1::runtime(error, "registered runtime semantics or geometry differ"))?;
        let ids = opening.read_for_registration_native_v1(&registration).map_err(|error| match error {
            kaspa_consensus_core::palw_gc2::original::OriginalOpeningError::Invalid(why) => Invalid(why),
            kaspa_consensus_core::palw_gc2::original::OriginalOpeningError::Capacity =>
                Gc2OriginalInputFaultV1::pending("GC2 prompt allocation unavailable"),
        })?;
        let input = runtime.derive_input(&anchor, parent, &ids)
            .map_err(|error| Gc2OriginalInputFaultV1::runtime(error, "canonical full-width input differs"))?;
        if let Some(owner) = &input_owner { owner.materialized_v1(); }
        verify(profile, &anchor, &runtime, &input, &registration, Hash64::from_bytes(funding)).map_err(Invalid)
    }

    pub(in crate::pipeline::virtual_processor) fn gc2_original_packet_v1(
        &self, parent: &PalwChainStateV2, selected_parent: BlockHash, close: &Block,
        reference: Moe2AwardReference, original: &Qf1OriginalCarrier<'_>,
    ) -> InputResult<VerifiedOriginalPacket> {
        self.with_gc2_original_input_v1(parent, selected_parent, close, reference, original, None,
            |profile, anchor, runtime, input, registration, funding| {
                VerifiedOriginalPacket::verify(profile, anchor, runtime, input, registration, funding, reference, original)
            })
    }

    pub(super) fn gc2_original_packet_from_warmed_v1(
        &self, parent: &PalwChainStateV2, cache: &Gc2OriginalContextCacheV1, close: &Block,
        reference: Moe2AwardReference, original: &Qf1OriginalCarrier<'_>,
    ) -> InputResult<VerifiedOriginalPacket> {
        let entry = cache.entries.iter().find(|entry| (entry.close, entry.slot, entry.reservation) ==
            (reference.close, reference.slot, reference.reservation))
            .ok_or_else(|| Gc2OriginalInputFaultV1::pending("GC2 context was not warmed for this template snapshot"))?;
        self.with_gc2_original_input_v1(parent, cache.selected_parent, close, reference, original, Some(entry),
            |profile, anchor, runtime, input, registration, funding| {
                VerifiedOriginalPacket::verify(profile, anchor, runtime, input, registration, funding, reference, original)
            })
    }

    pub(in crate::pipeline::virtual_processor) fn gc2_original_admission_input_v1(
        &self, parent: &PalwChainStateV2, selected_parent: BlockHash, close: &Block,
        reference: Moe2AwardReference, candidate: &Block,
    ) -> InputResult<VerifiedOriginalInput> {
        let original = Qf1OriginalCarrier::from_block(candidate)
            .map_err(|_| Gc2OriginalInputFaultV1::Invalid("missing or ambiguous Original"))?;
        self.with_gc2_original_input_v1(parent, selected_parent, close, reference, &original, None,
            |profile, anchor, runtime, input, registration, funding| {
                VerifiedOriginalInput::verify(profile, anchor, runtime, input, registration, funding, reference, candidate.hash(), &original)
            })
    }

    /// The selected header commits its semantic parent's state. Never mix
    /// the current holder with the root used to derive the numerical input.
    pub(crate) fn minimal_producer_work_v1(&self, selected_header: BlockHash, offer: Hash64, prompt: &[u32])
        -> io::Result<Option<kaspa_consensus_core::palw_fast_worker_v1::producer::ProducerWorkV1>> {
        use kaspa_consensus_core::palw_fast_worker_v1::producer::ProducerWorkV1;
        self.with_producer_view_v1(selected_header, || {
            let Some((state, close, proposal)) = self.gc2_proposal_source_v1(selected_header, ProposalLocation::Minimal { offer })?
                else { return Ok(None) };
            ProducerWorkV1::read(&self.native_redemption_params_v33, &state, selected_header, offer, &proposal, &close, prompt)
        })
    }

    pub(crate) fn gc2_work_proposal_v1(
        &self, selected_header: BlockHash, state_point: BlockHash, close: BlockHash, slot: u64, reservation: Hash64,
    ) -> io::Result<WorkProposalV1> {
        self.with_producer_view_v1(selected_header, || {
            let target = ProposalLocation::Registered { state_point, close, slot, reservation };
            self.gc2_proposal_source_v1(selected_header, target)?.map(|(_, _, proposal)| proposal)
                .ok_or_else(|| io::ErrorKind::WouldBlock.into())
        })
    }

    // The published candidate generation is guarded by the ConsensusApi
    // caller. Also require the persisted virtual view, native parent state
    // and import/pruning generation to stay consistent during reconstruction.
    fn with_producer_view_v1<T>(
        &self, tip: BlockHash, read: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<T> {
        self.gc2_checked_history_read_v1(|| {
            let snapshot = || {
                let view = self.virtual_stores.read().state.get().map_err(crate::consensus::reader_store_io_error)?;
                let parent = self.gc2_template_security_parent(&view)
                    .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e.to_string()))?;
                if parent != tip {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "selected GC2 header changed"));
                }
                Ok(view)
            };
            let before = snapshot()?;
            let result = read();
            let after = snapshot()?;
            if before.daa_score != after.daa_score || before.ghostdag_data.blue_score != after.ghostdag_data.blue_score
                || before.parents != after.parents {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "GC2 candidate changed during producer read"));
            }
            result
        })
    }

    fn gc2_proposal_source_v1(
        &self, selected_header: BlockHash, target: ProposalLocation,
    ) -> io::Result<Option<(Arc<NativeChainStateV1>, Block, WorkProposalV1)>> {
        use kaspa_consensus_core::palw_fast_worker_v1::producer::producer_locator;
        let pending = |why: String| io::Error::new(io::ErrorKind::WouldBlock, why);
        let selected_link = self.gc2_accepted_link_inner_checked_v1(selected_header)?;
        let parent = selected_link.parent();
        let state = self.palw_template_parent_checked_v1(parent)
            .map_err(|e| pending(format!("producer checked parent unavailable: {e:?}")))?;
        let (close_hash, slot, reservation) = match target {
            ProposalLocation::Minimal { offer } => {
                let Some(locator) = producer_locator(&state, offer)? else { return Ok(None) };
                if state.fast_exec_close(locator.0)?.is_none() {
                    return Err(pending("missing original native EXEC receipt".into()));
                }
                locator
            }
            ProposalLocation::Registered { state_point, close, slot, reservation } => {
                if parent != state_point {
                    return Err(pending("selected header does not commit the requested semantic parent".into()));
                }
                (close, slot, reservation)
            }
        };
        let close = self.qf1_source_block_at(&state, close_hash).map_err(crate::consensus::reader_store_io_error)?;
        if close.hash() != close_hash {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "proposal source differs from the selected close"));
        }
        let (_, registration, _) = state.execution_registration(&close, slot)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid selected accepted registration"))?;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(registration.open_daa)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "registration has no GC2 profile"))?;
        let required = if state.fast_exec_close(close_hash)?.is_some() {
            Some(state.fast_exec_required_transactions_v2(&close).map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => io::Error::new(io::ErrorKind::WouldBlock, error),
                _ => error,
            })?)
        } else { None };
        // Check the acceptance data inside the very restore_link visit that
        // authenticated this child. Never look up a second successor by height.
        let (anchor, _, accepted_child) = self.gc2_anchor_from_links_v1::<io::Error>(
            profile, selected_header, &close, slot, reservation,
            |block| self.with_accepted_link_inner_v1(block, |link, groups| {
                if link.parent() == close_hash {
                    if let Some(entries) = &required {
                        paid_close::check(close_hash, entries, groups, |i| close.transactions.get(i as usize).map(|tx|tx.id()))?;
                    }
                }
                Ok(link)
            }),
        )?;
        let proposal = WorkProposalV1::from_native(&self.native_redemption_params_v33, &state, selected_header,
            accepted_child, &anchor, &registration).map_err(|e| pending(format!("GC2 proposal context unavailable: {e:?}")))?;
        if proposal.selected_root != selected_link.parent_palw_commitment() {
            return Err(pending("selected parent root differs from accepted child commitment".into()));
        }
        Ok(Some((state, close, proposal)))
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    use kaspa_consensus_core::palw_gc2::runtime::RuntimeError;
    #[test]
    fn local_gc2_capacity_is_pending_but_invalid_input_is_not() {
        assert!(matches!(Gc2OriginalInputFaultV1::runtime(RuntimeError::Capacity, "input"), Gc2OriginalInputFaultV1::Pending(_)));
        for error in [RuntimeError::Input, RuntimeError::Geometry, RuntimeError::Binding] {
            assert!(matches!(Gc2OriginalInputFaultV1::runtime(error, "input"), Gc2OriginalInputFaultV1::Invalid("input")));
        }
    }
}
