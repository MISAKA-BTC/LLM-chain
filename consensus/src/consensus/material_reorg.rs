//! Local file reclamation, outside the consensus state root. A claim can be
//! absent at the sink while its original branch is still eligible. Enumerate
//! reversible native journals once per view, including merged sibling blocks.
use super::*;
use kaspa_consensus_core::{
    api::PalwMaterialGcObservationV1,
    palw_bond_budget_v1::{PALW_BUDGET_TABLE_CONSUMER_CONTRACT_V1, PALW_BUDGET_TABLE_MATERIAL_INCOME_V1, PalwMaterialIncomeV1},
    palw_material_release_recovery_v2::PALW_MATERIAL_RELEASE_RECOVERY_TABLE_V2,
    palw_monetary_material_v1::PALW_MONETARY_MATERIAL_TABLE_V1,
    palw_security_certification_v1::{
        CERTIFICATION_CLAIM_PREFIX_V1, PALW_SECURITY_CERTIFICATION_TABLE_V1, PalwClaimCertificationRowV1,
    },
    palw_state_v2::PalwDeltaEntryV2,
};

#[derive(PartialEq)]
struct Cut {
    generation: u64,
    gc2: bool,
    sink: BlockHash,
    boundary: BlockHash,
    epoch: u64,
    daa: u64,
    body_tips: Vec<BlockHash>,
}

#[derive(Default)]
pub(super) struct ReorgCache {
    epoch: Option<u64>,
    blocks: HashMap<BlockHash, Pins>,
    claim_entries: usize,
    approvals: Approvals,
    complete: Option<(Cut, Pins, bool)>,
}

#[derive(Default)]
struct Pins {
    claims: HashSet<Hash64>,
    unscoped_income: bool,
}

impl Pins {
    fn note(&mut self, entry: &PalwDeltaEntryV2) -> Result<(), String> {
        use PalwDeltaEntryV2 as D;
        match entry {
            D::Claim { key, .. } | D::DaClaim { key, .. } | D::PublicFpJob { key, .. } | D::DaSession { key: (key, _), .. } => {
                self.claims.insert(*key);
            }
            D::ExecV2Row { table, key, old, new } => {
                use kaspa_consensus_core::{
                    palw_state_v2::{PALW_EXEC_V2_TABLE_ROOTS_V1, PALW_EXEC_V2_TABLE_SLICES_V1},
                    palw_work_slice_v2::{PalwWorkRootV2, PalwWorkSliceRowV2},
                };
                if *table == PALW_EXEC_V2_TABLE_ROOTS_V1 {
                    self.claims.insert(borsh::from_slice(key).map_err(|e| e.to_string())?);
                    for bytes in old.iter().chain(new) {
                        self.claims.insert(borsh::from_slice::<PalwWorkRootV2>(bytes).map_err(|e| e.to_string())?.prefix_claim);
                    }
                } else if *table == PALW_EXEC_V2_TABLE_SLICES_V1 {
                    let (root, _): (Hash64, u32) = borsh::from_slice(key).map_err(|e| e.to_string())?;
                    self.claims.insert(root);
                    for bytes in old.iter().chain(new) {
                        self.claims.insert(borsh::from_slice::<PalwWorkSliceRowV2>(bytes).map_err(|e| e.to_string())?.evidence_root);
                    }
                }
            }
            D::Court { old, new, .. } => {
                self.claims.extend(old.iter().chain(new).map(|r| r.claim));
            }
            D::BondBudgetRow { table: PALW_BUDGET_TABLE_MATERIAL_INCOME_V1, old, new, .. } => {
                for bytes in old.iter().chain(new) {
                    let income: PalwMaterialIncomeV1 = borsh::from_slice(bytes).map_err(|e| e.to_string())?;
                    if let Some(root) = income.root {
                        self.claims.insert(root);
                    } else {
                        self.unscoped_income = true;
                    }
                }
            }
            D::KernelRouteRow { table: PALW_MONETARY_MATERIAL_TABLE_V1, old, new, .. } => {
                use kaspa_consensus_core::palw_monetary_material_v1::PalwMonetaryMaterialRowV1;
                for bytes in old.iter().chain(new) {
                    let row: PalwMonetaryMaterialRowV1 = borsh::from_slice(bytes).map_err(|e| e.to_string())?;
                    self.claims.insert(row.terms.root);
                    self.claims.extend(row.terms.dependencies.iter().copied());
                    self.claims.extend(row.native_binding.iter().map(|binding| binding.claim));
                }
            }
            D::KernelRouteRow { table: PALW_MATERIAL_RELEASE_RECOVERY_TABLE_V2, key, .. }
            | D::BondBudgetRow { table: PALW_BUDGET_TABLE_CONSUMER_CONTRACT_V1, key, .. } => {
                if let Ok(id) = key.as_slice().try_into() {
                    self.claims.insert(Hash64::from_bytes(id));
                }
            }
            D::KernelRouteRow { table: PALW_SECURITY_CERTIFICATION_TABLE_V1, key, old, new }
                if key.first() == Some(&CERTIFICATION_CLAIM_PREFIX_V1) =>
            {
                for bytes in old.iter().chain(new) {
                    let row: PalwClaimCertificationRowV1 = borsh::from_slice(bytes).map_err(|e| e.to_string())?;
                    self.claims.insert(Hash64::from_bytes(row.claim));
                }
            }
            D::KernelRouteRow { table, key, .. } => {
                self.claims.extend(
                    kaspa_consensus_core::palw_state_v2::court6h::retained_claim_from_delta(*table, key).map_err(|e| e.to_string())?,
                );
            }
            _ => {}
        }
        Ok(())
    }
}

impl Consensus {
    pub(super) fn material_import_epoch(&self) -> Result<u64, String> {
        let (session, stable) = self.virtual_processor.pruning_import_status().map_err(|e| e.to_string())?;
        if self.is_consensus_in_transitional_ibd_state()
            || !stable
            || session.active.is_some()
            || session.utxos_started
            || session.utxos_imported
        {
            return Err("material GC import is incomplete".into());
        }
        Ok(session.epoch)
    }

    pub(super) fn selected_material_owed(&self, claim: Hash64) -> Result<(bool, (Hash64, u64)), String> {
        let epoch = self.material_import_epoch()?;
        let (version, tip, view) = self.checked_sink_io_v1().map_err(|e| e.to_string())?;
        let now = view.daa_score;
        let snapshot = self.virtual_processor.palw_resident_at_v1(tip);
        let owed = palw_material_hold::material_owed_from_snapshot_v1(true, tip, snapshot, |state| {
            kaspa_consensus_core::palw_da_rcore_v1::palw_capture_owed_v1(state, &self.config.params, claim, now)
                || self.court_material_owed_v1(state, claim).unwrap_or(true)
        })?;
        let (after, at, _) = self.checked_sink_io_v1().map_err(|e| e.to_string())?;
        if epoch != self.material_import_epoch()? || (version, tip) != (after, at) {
            return Err("material GC selected ledger changed".into());
        }
        Ok((owed, (tip, now)))
    }

    fn material_reorg_cut(&self) -> Result<Cut, String> {
        let epoch = self.material_import_epoch()?;
        let (generation, sink, view) = self.checked_sink_io_v1().map_err(|e| e.to_string())?;
        let mut tips = self.body_tips_store.read().get().map_err(|e| e.to_string())?.read().iter().copied().collect_vec();
        tips.sort_unstable();
        let point = self.pruning_point_store.read().pruning_point().map_err(|e| e.to_string())?;
        Ok(Cut {
            generation,
            sink,
            gc2: self.config.params.isolated_gc2_profile_at(view.daa_score).is_some(),
            boundary: self.virtual_processor.virtual_finality_point(&view.ghostdag_data, point),
            daa: view.daa_score,
            epoch,
            body_tips: tips,
        })
    }

    pub(super) fn material_reorg_pinned(&self, claim: Hash64, recheck: bool) -> Result<PalwMaterialGcObservationV1, String> {
        let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &self.config.params.palw_consensus_mode
        else {
            return Ok((false, None, "inactive"));
        };
        let sequence = self.db.latest_sequence_number();
        let before = self.material_reorg_cut()?;
        if let (true, point) = self.selected_material_owed(claim)? {
            return Ok((true, Some(point), "selected"));
        }
        let _pruning = self.pruning_lock.blocking_read();
        let cut = self.material_reorg_cut()?;
        if before != cut {
            return Err("material GC selected state changed before inventory".into());
        }
        if cut.gc2 && cut.boundary != self.config.params.genesis.hash {
            self.check_material_finality(cut.generation, cut.sink, cut.boundary)?;
        }
        let mut cached = self.reorg_material.try_lock().ok_or("material GC history reader busy")?;
        if recheck && cached.complete.as_ref().is_none_or(|(previous, _, _)| *previous != cut) {
            return Err("material GC needs a new planning pass".into());
        }
        if cached.epoch != Some(cut.epoch) {
            *cached = ReorgCache { epoch: Some(cut.epoch), ..Default::default() };
        }
        if cached.complete.as_ref().is_none_or(|(previous, _, volatile)| *previous != cut || *volatile) {
            if cached.complete.as_ref().is_none_or(|(old, _, _)| old != &cut) {
                cached.approvals = Approvals::default();
            }
            let mut pending = VecDeque::from([cut.boundary]);
            let mut visited = HashSet::from([cut.boundary]);
            let mut inventory = Pins::default();
            let mut volatile = false;
            // Work limits on a local maintenance pass. A capacity refusal
            // retains files and leaves block processing independent of GC.
            let mut wire = 64u64 << 20;
            while let Some(parent) = pending.pop_front() {
                let children = self.services.relations_service.get_children(parent).map_err(|e| e.to_string())?;
                for &child in children.read().iter() {
                    if !visited.insert(child) {
                        continue;
                    }
                    if visited.len() > 16_384 {
                        return Err("material GC reversible history exceeds block budget".into());
                    }
                    // DAG merge links also point here. A chain that cannot extend
                    // the finality point cannot be restored by a permitted reorg.
                    let reach = &self.services.reachability_service;
                    let reversible = if cut.gc2 {
                        reach.try_is_dag_ancestor_of(cut.boundary, child)
                    } else {
                        reach.try_is_chain_ancestor_of(cut.boundary, child)
                    };
                    if !reversible.map_err(|e| e.to_string())? {
                        continue;
                    }
                    pending.push_back(child);
                    if let Some(pins) = cached.blocks.get(&child) {
                        inventory.claims.extend(pins.claims.iter().copied());
                        inventory.unscoped_income |= pins.unscoped_income;
                        continue;
                    }
                    let delta = {
                        let store = self.storage.palw_state_v2_store.read();
                        if store.has_delta(child).map_err(|e| e.to_string())? {
                            if recheck {
                                return Err("material GC found a newly accepted journal; retry planning".into());
                            }
                            Some(store.delta_of_retained_bounded_v2(child, wire, 128 << 20).map_err(|e| e.to_string())?)
                        } else {
                            None
                        }
                    };
                    if let Some((delta, bytes, _)) = delta {
                        wire = wire.checked_sub(bytes).ok_or("material GC reversible history exceeds byte budget")?;
                        let mut pins = Pins::default();
                        for entry in &delta.entries {
                            pins.note(entry)?;
                        }
                        inventory.claims.extend(pins.claims.iter().copied());
                        inventory.unscoped_income |= pins.unscoped_income;
                        if cached.blocks.len() < 16_384 && cached.claim_entries + pins.claims.len() <= 131_072 {
                            cached.claim_entries += pins.claims.len();
                            cached.blocks.insert(child, pins);
                        }
                    } else {
                        volatile = true;
                        let status = self.statuses_store.read().get(child).map_err(|e| e.to_string())?;
                        if status == BlockStatus::StatusUTXOValid {
                            return Err("material GC lacks the accepted reversible delta".into());
                        }
                        // A pending body has no accepted obligations yet. Retain
                        // a lead's capture if its header already names that claim.
                        let header = self.headers_store.get_header(child).map_err(|e| e.to_string())?;
                        if let Ok(signed) =
                            kaspa_consensus_core::palw_attempt_material_v3::native_attempt_base_v3(&header.palw_commitment)
                        {
                            inventory.claims.insert(kaspa_consensus_core::palw_attempt_v2::attempt_id_v2(&signed.attempt));
                        }
                    }
                }
            }
            if cut != self.material_reorg_cut()? {
                return Err("material GC reversible view changed".into());
            }
            cached.blocks.retain(|block, _| visited.contains(block) && *block != cut.boundary);
            cached.claim_entries = cached.blocks.values().map(|pins| pins.claims.len()).sum();
            cached.complete = Some((cut, inventory, volatile));
        }
        let (cut, inventory, _) = cached.complete.as_ref().unwrap();
        // The inventory includes reversible siblings and pending headers.
        // Its sink identifies the evaluation cut, not a particular sibling.
        let point = Some((cut.sink, cut.daa));
        if inventory.claims.contains(&claim) {
            return Ok((true, point, "reversible"));
        }
        let boundary_daa = self.headers_store.get_daa_score(cut.boundary).map_err(|e| e.to_string())?;
        let snapshot = self.virtual_processor.palw_resident_at_v1(cut.sink);
        let pinned = palw_material_hold::material_owed_from_snapshot_v1(true, cut.sink, snapshot, |state| {
            let params = &self.config.params;
            let old = inventory.unscoped_income
                && state
                    .claim(&claim)
                    .is_some_and(|row| bundle.state.material_income_from().is_some_and(|start| row.accepted_daa < start));
            let exec = state.exec_v2_state_v1();
            let related = exec.roots.iter().any(|(root, work)| {
                (*root == claim && inventory.claims.contains(&work.prefix_claim))
                    || (work.prefix_claim == claim && inventory.claims.contains(root))
            }) || exec.slices.iter().any(|((root, _), slice)| {
                (*root == claim && inventory.claims.contains(&slice.evidence_root))
                    || (slice.evidence_root == claim && inventory.claims.contains(root))
            });
            old || related
                || [
                    boundary_daa,
                    cut.daa,
                    params.palw_rcore_plus_fence().map_or(u64::MAX, |f| f.daa_score()),
                    bundle.state.material_income_from().unwrap_or(u64::MAX),
                ]
                .into_iter()
                .filter(|at| (boundary_daa..=cut.daa).contains(at))
                .any(|at| kaspa_consensus_core::palw_da_rcore_v1::palw_capture_owed_v1(state, params, claim, at))
        })?;
        if !pinned && *cut != self.material_reorg_cut()? {
            return Err("material GC reversible view changed".into());
        }
        if recheck && !pinned {
            if sequence != self.db.latest_sequence_number() {
                return Err("material GC database changed during recheck".into());
            }
            cached.approvals.record(sequence, claim)?;
        }
        Ok((pinned, point, if pinned { "reversible_window" } else { "clear" }))
    }
}

/// Only rechecks from one database sequence and one Cut can be consumed
/// together. Planning, a lost race or an interrupted unlink confers no right.
#[derive(Default)]
struct Approvals {
    sequence: Option<u64>,
    clear: HashSet<Hash64>,
}

impl Approvals {
    fn record(&mut self, sequence: u64, claim: Hash64) -> Result<(), String> {
        if self.sequence != Some(sequence) {
            self.clear.clear();
            self.sequence = Some(sequence);
        }
        if self.clear.len() >= 131_072 {
            *self = Self::default();
            return Err("material GC approval inventory full".into());
        }
        self.clear.insert(claim);
        Ok(())
    }

    fn consume(&mut self, sequence: u64, claims: &[Hash64]) -> bool {
        let valid = self.sequence == Some(sequence) && !claims.is_empty() && claims.iter().all(|id| self.clear.contains(id));
        for id in claims {
            self.clear.remove(id);
        }
        valid
    }
}

impl Consensus {
    /// The caller already pins the manager instance and pruning session.
    /// Never block on a writer or do journal fsync inside this short section.
    pub(super) fn with_material_gc_cut(
        &self,
        selected: Option<(Hash64, u64)>,
        claims: &[Hash64],
        action: &mut dyn FnMut() -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        use std::io::ErrorKind::WouldBlock;
        if !matches!(&self.config.params.palw_consensus_mode, kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(_)) {
            return if selected.is_none() && !claims.is_empty() { action() } else { Err(WouldBlock.into()) };
        }
        let mut cached = self.reorg_material.try_lock().ok_or(WouldBlock)?;
        let _import = self.virtual_processor.pruning_import_session_lock.try_lock().ok_or(WouldBlock)?;
        let _view = self.virtual_stores.try_read().ok_or(WouldBlock)?;
        let meta = self.pruning_meta_stores.try_read().ok_or(WouldBlock)?;
        let import = meta.import_session().map_err(|_| WouldBlock)?;
        if !self.processors_started.load(Ordering::Acquire)
            || self.is_consensus_exiting.load(Ordering::Acquire)
            || !meta.try_is_anticone_fully_synced().unwrap_or(false)
            || !meta.try_pruning_utxoset_stable_flag().unwrap_or(false)
            || import.active.is_some()
            || import.utxos_started
            || import.utxos_imported
        {
            return Err(WouldBlock.into());
        }
        let _tips = self.body_tips_store.try_read().ok_or(WouldBlock)?;
        let _statuses = self.statuses_store.try_read().ok_or(WouldBlock)?;
        let _native = self.storage.palw_state_v2_store.try_read().ok_or(WouldBlock)?;
        let (version, tip, view) = self.checked_sink_io_v1()?;
        let (cut, _, _) = cached.complete.as_ref().ok_or(WouldBlock)?;
        if cut.epoch != import.epoch
            || (cut.generation, cut.sink, cut.daa) != (version, tip, view.daa_score)
            || selected != Some((tip, view.daa_score))
            || !cached.approvals.consume(self.db.latest_sequence_number(), claims)
        {
            return Err(WouldBlock.into());
        }
        action()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_unlink_requires_all_claims_in_one_cut_and_consumes_once() {
        let [a, b] = [1, 2].map(Hash64::from_u64_word);
        let mut checks = Approvals::default();
        checks.record(3, a).unwrap();
        checks.record(4, b).unwrap();
        assert!(!checks.consume(4, &[a, b]));
        assert!(!checks.consume(4, &[]));
        checks.record(4, a).unwrap();
        checks.record(4, b).unwrap();
        assert!(checks.consume(4, &[a, b]));
        assert!(!checks.consume(4, &[a]));
        checks.record(4, a).unwrap();
        assert!(!checks.consume(5, &[a]));
    }

    #[test]
    fn equal_height_and_tip_cannot_reuse_import_or_branch_approvals() {
        let cut = |generation, epoch| Cut {
            generation,
            epoch,
            sink: Hash64::from_u64_word(4),
            boundary: Hash64::from_u64_word(2),
            daa: 64,
            gc2: true,
            body_tips: vec![],
        };
        assert!(cut(1, 1) != cut(3, 1));
        assert!(cut(1, 1) != cut(1, 2));
    }
}
