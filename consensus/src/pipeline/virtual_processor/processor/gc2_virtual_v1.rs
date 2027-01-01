//! Ordinary GC2 virtual resolution. The secure winner and confirmation frontier
//! use authenticated credit and accepted SecurityParent links. A body tip can
//! extend the execution ledger only after the ordinary UTXO/native fold succeeds.
use super::*;
mod control_order;
mod market_safety;
mod parallel;
use crate::model::stores::gc2_ledger::{self, DbGc2LedgerStore, Gc2VirtualSidecarV1, Gc2VirtualSidecarV2};
use kaspa_consensus_core::palw_gc2::{credit::CertifiedCreditIndex,profile::Gc2Profile};

pub(super) fn local(reason:impl std::fmt::Display)->PalwLocalTransitionFaultV1 {
    kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<VirtualStateProcessor>(
        "GC2 virtual resolution",&reason.to_string()).into()
}

fn rule(error: RuleError)->PalwLocalTransitionFaultV1 {
    match error {
        RuleError::ConsensusExiting=>PalwLocalTransitionFaultV1::Shutdown,
        RuleError::LocalNativeCapacityUnavailable(why)=>why.into(),
        RuleError::LocalNativeStateContextUnavailable(why)=>PalwLocalTransitionFaultV1::Context(why),
        other=>local(other),
    }
}

impl VirtualStateProcessor {
    pub(super) fn gc2_executed_evm_root_v1(&self, block:BlockHash)->Result<Option<Hash64>,PalwLocalTransitionFaultV1>{
        let header=self.headers_store.get_header(block).map_err(local)?;
        if block==self.genesis.hash || header.daa_score<self.evm_activation_daa_score{return Ok(None)}
        let root=self.evm_header_store.get(block).map_err(local)?.commitment_root();
        if root!=header.evm_commitment_root{return Err(local("GC2 EVM header/execution commitment mismatch"))}
        Ok(Some(root))
    }

    pub(crate) fn gc2_checked_publication_v1(&self,profile:Gc2Profile)->std::io::Result<(BlockHash,Option<kaspa_consensus_core::evm::CanonicalEvmHeads>)>{
        self.gc2_checked_market_publication_v1(profile).map(|(tip, _, heads)| (tip, heads))
    }

    /// The confirmed security prefix and latest ledger must refer to the same
    /// verified publication even when the EVM tags are not active yet.
    pub(crate) fn gc2_checked_market_publication_v1(
        &self, profile: Gc2Profile,
    ) -> std::io::Result<(BlockHash, BlockHash, Option<kaspa_consensus_core::evm::CanonicalEvmHeads>)> {
        self.gc2_check_publication_index_v1(profile, None, 0)
    }

    pub(super) fn gc2_check_publication_index_v1(
        &self, profile: Gc2Profile, restored: Option<kaspa_consensus_core::palw_gc2::credit::observed::ObservedCreditIndex>, unpublished: u32,
    ) -> std::io::Result<(BlockHash, BlockHash, Option<kaspa_consensus_core::evm::CanonicalEvmHeads>)> {
        use std::io::{Error,ErrorKind};
        use crate::consensus::reader_store_io_error;
        let pending=|why:String|Error::new(ErrorKind::WouldBlock,why);
        // Recovery must verify the same retained observation even under a
        // safety stop. Only external consumers rely on a positive safe tag.
        let recovery = restored.is_some();
        if !recovery && self.gc2_replay_pending_v1() {
            return Err(pending("GC2 restart is reconstructing the published acceptance and credit set".into()));
        }
        let invalid=|why:&'static str|Error::new(ErrorKind::InvalidData,why);
        self.gc2_checked_history_read_v1(||{
            let (generation,state,published)=self.lkg_virtual_state.load_gc2_versioned();
            let Some(row)=published else{return Err(pending("GC2 published virtual unavailable".into()))};
            row.check_view(profile,&state).map_err(reader_store_io_error)?;
            let confirmed=row.confirmed_head().ok_or_else(||pending("GC2 confirmed publication unavailable".into()))?;
            self.gc2_verified_bootstrap_v1(profile)?;
            let tip=self.gc2_virtual_ledger_tip_v1(&state).map_err(|why|pending(why.to_string()))?;
            let capture = if restored.is_some() { Some(self.palw_historical_view_checked_v1()?) } else { None };
            let parent=self.palw_certificate_state_v1(tip, capture)?;
            if parent.committed_root()!=row.parent_palw_commitment{return Err(invalid("GC2 published native parent commitment differs"))}
            let stopped = parent.state().gc2_consensus_fault_receipt(profile.id())?.is_some();
            if stopped && !recovery {
                return Err(pending("GC2 selected Court fault suspends confirmation".into()));
            }
            let observed = match restored {
                Some(index) => index,
                None => self.gc2_observed_index_v1(profile)?,
            };
            let index=observed.checked_index().map_err(|error|pending(format!("GC2 observed index: {error:?}")))?;
            let root=index.root().map_err(|_|invalid("GC2 observed index encoding failed"))?;
            let (selected,frontier)=self.gc2_credit_heads_v1(profile,index,root)?;
            if root!=row.certified_index{return Err(pending("GC2 newer credit observations await publication".into()))}
            if (selected,frontier)!=(row.secure_head,confirmed)
                || self.gc2_route_v1(profile,selected,tip,false)?.distance.is_none(){
                return Err(invalid("GC2 published head differs from complete authenticated credit history"));
            }
            parent.state().check_selected_gc2_credit_coverage_v1(profile, &observed)?;
            let expected=if self.gc2_executed_evm_root_v1(tip).map_err(|e|pending(e.to_string()))?.is_some(){
                let safe=if stopped { Hash64::default() } else {
                    self.gc2_executed_evm_root_v1(confirmed).map_err(|e|pending(e.to_string()))?.map(|_|confirmed).unwrap_or_default()
                };
                Some(kaspa_consensus_core::evm::CanonicalEvmHeads{latest:tip,safe,finalized:Hash64::default()})
            }else{None};
            if let Some(expected)=&expected{
                let stored=self.evm_heads_store.read().get().map_err(reader_store_io_error)?;
                // Older stores persisted the observed tag even under a fault.
                // Recovery can authenticate it without exposing it as safe.
                let old_stopped_tag = recovery && stopped && stored.safe == confirmed
                    && self.gc2_executed_evm_root_v1(confirmed).map_err(|e|pending(e.to_string()))?.is_some();
                if stored.latest!=expected.latest || (stored.safe!=expected.safe && !old_stopped_tag) || stored.finalized!=expected.finalized{
                    return Err(invalid("GC2 published EVM tags differ from authenticated execution"));
                }
            }
            self.check_palw_historical_state_v1(&parent)?;
            let archive=self.gc2_certificate_archive.lock();
            if self.lkg_virtual_state.load_versioned().0 != generation
                || archive.metadata_count(profile).map_err(reader_store_io_error)?.checked_sub(unpublished).map(|n| n as usize) != Some(observed.len())
                || (unpublished > 0 && archive.pending_count(profile).map_err(reader_store_io_error)? != unpublished)
                || (unpublished == 0 && archive.publication_pending(profile).map_err(reader_store_io_error)?) {
                return Err(pending("GC2 publication changed while checking its heads".into()));
            }
            Ok((tip,confirmed,expected))
        })
    }

    pub(super) fn resolve_gc2_virtual_v1(&self, virtual_read:RwLockUpgradableReadGuard<'_,VirtualStores>,
        previous:Arc<VirtualState>, profile:Gc2Profile, tips:Vec<BlockHash>)->Result<(),PalwLocalTransitionFaultV1>{
        use crate::model::stores::gc2_bootstrap::recovery::availability::Wait;
        self.check_shutdown_boundary()?;
        self.gc2_wake.require_storage()?;
        let adoption=self.gc2_verified_bootstrap_v1(profile).map_err(|e| self.gc2_wake.history_fault(e))?;
        let manifest=profile.manifest();
        if adoption.profile_id()!=profile.id() || adoption.commitments()!=&manifest.bootstrap {
            return Err(local("GC2 native adoption differs from manifest"));
        }
        if CertifiedCreditIndex::default().root().map_err(|why|local(format!("{why:?}")))?!=manifest.bootstrap.certified_index{
            return Err(local("GC2 adopted checkpoint has unavailable initial credit opening"));
        }
        let previous_tip=self.gc2_virtual_ledger_tip_v1(&previous)?;
        // Preserve the no-work restart fast path only after reopening the
        // complete observation and accepting-parent fold. Use the raw set,
        // not a normalized projection that may have hidden a new lane.
        let unchanged = self.gc2_reopen.needs_history() && tips.len() == previous.parents.len()
            && previous.parents.iter().all(|parent| tips.contains(parent));
        let mut tips=tips;
        // Lane tips can hide an ordinary body tip. They are never candidates
        // for a ledger link or a provisional chain distance.
        let isolated = profile.manifest().exec_annex.is_some();
        if isolated || profile.exec_annex_activation_daa().is_some() {
            // Preserve the old isolated order. A prospective public contract
            // must not reorder pre-cut tips when replaying its predecessor.
            let mut normalize = isolated;
            for tip in &mut tips {
                let h = self.headers_store.get_header(*tip).map_err(|e| self.gc2_wake.read_fault(e))?;
                if h.pow_algo_id == kaspa_consensus_core::pow_layer0::POW_ALGO_ID_PALW_ROUND_V1
                    && (isolated || profile.exec_annex_at(h.daa_score))
                {
                    *tip = self.ghostdag_store.get_selected_parent(*tip).map_err(|e| self.gc2_wake.read_fault(e))?;
                    normalize = true;
                }
            }
            if normalize {
                tips.sort_unstable();
                tips.dedup();
            }
        }
        // A challenger does not first need to win the global credit comparison
        // to have its ordinary bodies executed and published C1 frames observed.
        // These are detached per-block commits. The canonical state is committed
        // once below, after rebuilding the complete observation index.
        let priority=self.gc2_outstanding_candidate_slice_v1(previous_tip);
        tips.sort_unstable_by_key(|id|(Some(*id)!=priority,*id));
        for &tip in &tips {
            self.check_shutdown_boundary()?;
            if self.statuses_store.read().get(tip).map_err(|e| self.gc2_wake.read_fault(e))?!=kaspa_consensus_core::blockstatus::BlockStatus::StatusUTXOPendingVerification {
                continue;
            }
            let header=self.headers_store.get_header(tip).map_err(|e| self.gc2_wake.read_fault(e))?;
            if !profile.active_at(header.daa_score){continue;}
            match self.gc2_route_v1(profile,manifest.bootstrap.block,tip,true) {
                Ok(route) if route.distance.is_some()=>(),
                Ok(_)=>continue,
                Err(error) if Wait::classify(&error).is_some() => return Err(self.gc2_wake.history_fault(error)),
                Err(error)=>{debug!("GC2 pending declared ancestry for {tip}: {error}");continue;}
            }
            let mut diff=previous.utxo_diff.clone().to_reversed();
            let mut bonds=self.initial_active_bond_view();
            match self.calculate_utxo_state_relatively_inner_v1(&virtual_read,&mut diff,&mut bonds,previous_tip,tip,true) {
                Ok(_)=>(),
                Err(PalwLocalTransitionFaultV1::Shutdown)=>return Err(PalwLocalTransitionFaultV1::Shutdown),
                Err(why) if self.gc2_outstanding_candidate_slice_v1(previous_tip)==Some(tip)=>return Err(why),
                Err(why)=>{debug!("GC2 challenger {tip} awaits ordinary local execution: {why}");}
            }
        }
        if self.gc2_reopen.needs_history() {
            // Detached candidates may just have supplied a missing historical
            // source. A partial scan or a legacy sidecar is never publishable.
            let confirmed = self.replay_gc2_publication_v1(profile, &virtual_read).map_err(|e| self.gc2_wake.history_fault(e))?;
            let archive = self.gc2_certificate_archive.lock();
            let pending = archive.publication_pending(profile).map_err(|e| self.gc2_wake.read_fault(e))?;
            if self.gc2_reopen.checked(confirmed, unchanged, pending) {
                // No new observation, tip or publication format. Retain the
                // exact old generation, without issuing spurious notifications.
                return Ok(());
            }
        }
        let observed=self.gc2_observed_index_v1(profile).map_err(|e| self.gc2_wake.history_fault(e))?;
        let max_scratch=(observed.len() as u64).checked_add(tips.len() as u64+2)
            .and_then(|n|n.checked_mul(768)).and_then(|n|n.checked_add(4096)).ok_or_else(||local("GC2 selection scratch overflow"))?;
        let _scratch=kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(max_scratch).map_err(|e| self.gc2_wake.reservation_fault(e))?;
        let index=observed.checked_index().map_err(|why|local(format!("GC2 observed credits: {why:?}")))?;
        let certified_index=index.root().map_err(|why|local(format!("GC2 credit root: {why:?}")))?;
        let (winner,confirmed)=self.gc2_credit_heads_v1(profile,index,certified_index).map_err(|e| self.gc2_wake.history_fault(e))?;
        let ledger_store=DbGc2LedgerStore::new(self.db.clone());
        let old=ledger_store.virtual_record().map_err(|e| self.gc2_wake.read_fault(e))?;
        let generation=old.map_or(Some(1),|r|r.generation.checked_add(1)).ok_or_else(||local("GC2 virtual generation exhausted"))?;
        // Compare only descendants of the secure head. W11 uses accepted
        // physical paths for ancestry, not their raw length for preference.
        let control_lane = self.native_redemption_params_v33.palw_tb1_carriage.is_some();
        let control_view = control_lane.then(||self.palw_historical_view_checked_v1())
            .transpose().map_err(|e|self.gc2_wake.history_fault(e))?;
        let mut provisional=Vec::with_capacity(tips.len()+2);
        for tip in tips.into_iter().chain([previous_tip,winner]){
            self.check_shutdown_boundary()?;
            if provisional.iter().any(|&(_,id)|id==tip){continue;}
            // W11 compares only completed folds. Pending tips were offered
            // ordinary execution above. A declared link cannot rank a branch.
            if control_lane && tip != winner && self.statuses_store.read().get(tip)
                .map_err(|e| self.gc2_wake.read_fault(e))? != kaspa_consensus_core::blockstatus::BlockStatus::StatusUTXOValid {
                continue;
            }
            let path=match self.gc2_route_v1(profile,winner,tip,!control_lane){
                Ok(path)=>path,
                Err(error) if control_lane || Wait::classify(&error).is_some() => return Err(self.gc2_wake.history_fault(error)),
                Err(error) if tip!=winner && matches!(error.kind(),std::io::ErrorKind::InvalidData
                    |std::io::ErrorKind::WouldBlock|std::io::ErrorKind::NotFound)=>continue,
                Err(error)=>return Err(local(error)),
            };
            if let Some(distance)=path.distance{provisional.push((distance,tip));}
        }
        if let Some(view) = control_view {
            self.order_control_tips(profile,winner,&mut provisional,view).map_err(|e|self.gc2_wake.history_fault(e))?;
        } else {
            provisional.sort_unstable_by(|a,b|b.0.cmp(&a.0).then_with(||a.1.cmp(&b.1)));
        }
        let mut choice=None;
        for &(_,candidate) in &provisional{
            let mut diff=previous.utxo_diff.clone().to_reversed();
            let mut bonds=self.initial_active_bond_view();
            let tip=self.calculate_utxo_state_relatively_inner_v1(&virtual_read,&mut diff,&mut bonds,previous_tip,candidate,true)?;
            if tip!=candidate || !self.gc2_is_chain_ancestor_inner_checked_v1(winner,tip).map_err(|e| self.gc2_wake.history_fault(e))?{continue}
            let native=self.palw_historical_state_checked_v1(tip).map_err(|e| self.gc2_wake.history_fault(e))?;
            let (parents,raw)=self.gc2_parallel_parents(profile,&native,
                provisional.iter().map(|&(_,id)|id))?;
            if !profile.active_at(self.window_manager.block_daa_window(&raw).map_err(local)?.daa_score){continue}
            let multiset=self.utxo_multisets_store.get(tip).map_err(|e| self.gc2_wake.read_fault(e))?;
            let parent_utxo=multiset.clone().finalize();
            let parent_evm=self.gc2_executed_evm_root_v1(tip)?;
            let confirmed_evm=self.gc2_executed_evm_root_v1(confirmed)?;
            let (next,order)=self.calculate_virtual_fold_v1(&virtual_read,parents,raw,multiset,&mut diff,&bonds,Some(&native)).map_err(rule)?;
            let sidecar=Gc2VirtualSidecarV2{base:Gc2VirtualSidecarV1{version:1,protocol_profile:profile.id(),
                network:manifest.network,genesis:manifest.genesis,ledger_tip:tip,secure_head:winner,parent_palw_commitment:native.committed_root(),
                parent_utxo_commitment:parent_utxo,parent_evm_commitment:parent_evm.unwrap_or_default(),
                effective_order:order.ok_or_else(||local("GC2 virtual fold omitted its effective order"))?,
                virtual_binding:gc2_ledger::virtual_binding(profile,&next).map_err(local)?,certified_index,generation},confirmed_head:confirmed};
            choice=Some((native,next,diff,sidecar,parent_evm,confirmed_evm));break;
        }
        let (native,next,diff,sidecar,parent_evm,confirmed_evm)=choice.ok_or_else(||local("GC2 has no verified active ledger descendant of the secure head"))?;
        let tip=sidecar.base.ledger_tip;
        let fault = native.state().gc2_consensus_fault_receipt(profile.id()).map_err(local)?;
        let stopped = fault.is_some();
        native.state().check_selected_gc2_credit_coverage_v1(profile, &observed).map_err(local)?;
        let market_stop = self.market_stop_record_v1(profile, old.and_then(|row| row.confirmed_head()), previous.daa_score, confirmed, native.state())
            .map_err(local)?;
        let path=self.ledger_chain_path_v1(previous_tip,tip)?;
        // Check the actual chosen parent while history reads are still
        // possible. A failed local check never changes the selected branch.
        let veto = adoption.writer_veto(self, &self.native_redemption_params_v33, sidecar, native.state(), fault, || {
            // Only the preceding durable publication under this virtual
            // read guard may supply receipts for the writer check.
            old.filter(|row| row.ledger_tip == previous_tip && self.lkg_virtual_state.load_gc2_versioned().2 == old)
        }, |low, high| {
            let view = self.palw_historical_view_checked_v1()?;
            super::gc2_ancestry_v1::resume_route(view.chain_history_scope_v1(),
                || self.check_palw_historical_view_v1(&view),
                || self.gc2_is_chain_ancestor_inner_checked_v1(low, high))
        });
        let notify_path=self.notification_root.has_subscription(EventType::VirtualChainChanged);
        let acceptance=if notify_path{Some(path.added.iter().map(|id| {
            match self.acceptance_data_store.get(*id) {
                Ok(data) => Ok(data),
                Err(StoreError::KeyNotFound(_)) => self.accepted_data_for_read_v1(*id).map_err(|e| self.gc2_wake.history_fault(e)),
                Err(e) => Err(self.gc2_wake.read_fault(e)),
            }
        }).collect::<Result<Vec<_>,_>>()?)}else{None};
        let sink_blue=self.headers_store.get_header(tip).map_err(|e| self.gc2_wake.read_fault(e))?.blue_score;
        self.check_shutdown_boundary()?;
        let _pruning=self.pruning_lock.blocking_read();
        self.check_palw_historical_state_v1(&native).map_err(|e| self.gc2_wake.history_fault(e))?;
        // Archive insertions and verified snapshots share this lock. An archive
        // insertion during candidate work invalidates this complete calculation.
        let archive=self.gc2_certificate_archive.lock();
        if archive.metadata_count(profile).map_err(|e| self.gc2_wake.read_fault(e))? as usize != observed.len(){
            return Err(local("GC2 certificate archive advanced during selection"));
        }
        self.gc2_wake.require_storage()?;
        let mut writer=RwLockUpgradableReadGuard::upgrade(virtual_read);
        let mut selected=self.selected_chain_store.write();
        let mut native_store=self.palw_state_v2_store.write();
        let mut batch=WriteBatch::default();
        archive.stage_publication(&mut batch, profile).map_err(local)?;
        market_safety::stage(&mut batch, market_stop);
        let pending=writer.state.stage_gc2_batch(&mut batch,next.clone(),profile,sidecar).map_err(local)?;
        let _tip_write=native_store.set_tip_batch_tracked_v1(&mut batch,tip,native.state()).map_err(local)?;
        let mut evm_store=self.evm_heads_store.write();
        if self.evm_activation_daa_score!=u64::MAX{
            let heads=kaspa_consensus_core::evm::CanonicalEvmHeads{latest:parent_evm.map(|_|tip).unwrap_or_default(),
                safe:confirmed_evm.filter(|_| !stopped).map(|_|confirmed).unwrap_or_default(),finalized:Hash64::default()};
            evm_store.set_batch(&mut batch,heads).expect("native store must stage atomically after cache-backed index work begins");
            evm_store.set_native_batch(&mut batch,None).expect("native store must stage atomically after cache-backed index work begins");
            evm_store.set_native_finalized_publication_batch(&mut batch,None).expect("native store must stage atomically after cache-backed index work begins");
        }
        writer.utxo_set.write_diff_batch(&mut batch,&diff).expect("native store must stage atomically after cache-backed index work begins");
        self.stage_evm_deposit_locks(&mut batch,&diff);
        selected.apply_changes(&mut batch,&path).expect("native store must stage atomically after cache-backed index work begins");
        self.stage_dns_bond_mutations(&mut batch,&path);
        self.update_dns_state(&mut batch,tip);
        self.update_evm_canonical_number_map(&mut batch,&path);
        self.update_epoch_accumulator(&mut batch,tip);
        // As elsewhere in the virtual processor, storage failure is fatal once
        // legacy indexed writers have staged cache entries. Never serve them
        // as a successful generation or continue after a failed durable write.
        // No fallible staging remains. Revoke both leases before a new
        // durable view or its in-memory publication can become visible.
        if let Some(veto) = veto {
            let reason = veto.withdraw();
            warn!("GC2 selected writer suspended before publishing {tip}: {reason}");
        }
        self.write_pruning_import_barrier(batch);
        writer.state.publish_gc2_committed(pending,!path.removed.is_empty()).expect("GC2 durable virtual publication must rebind its committed bytes");
        self.gc2_reopen.published();
        if self.native_redemption_params_v33.native_pq_launch().is_some() && let Some(owners)=self.pq_deposit_owners.lock().as_mut(){owners.apply(&diff);}
        drop(evm_store);drop(native_store);drop(selected);drop(writer);drop(archive);drop(_pruning);
        self.notification_root.notify(Notification::NewBlockTemplate(NewBlockTemplateNotification{})).expect("open notifications");
        self.notification_root.notify(Notification::UtxosChanged(UtxosChangedNotification::new(Arc::new(diff),Arc::new(next.parents.clone())))).expect("open notifications");
        self.notification_root.notify(Notification::SinkBlueScoreChanged(SinkBlueScoreChangedNotification::new(sink_blue))).expect("open notifications");
        self.notification_root.notify(Notification::VirtualDaaScoreChanged(VirtualDaaScoreChangedNotification::new(next.daa_score))).expect("open notifications");
        self.emit_palw_panel_notifications();
        if let Some(acceptance)=acceptance{
            let path=path.into_limited_path(None);
            self.notification_root.notify(Notification::VirtualChainChanged(VirtualChainChangedNotification::new(path.added.into(),path.removed.into(),Arc::new(acceptance))))
                .expect("open notifications");
        }
        Ok(())
    }
}
