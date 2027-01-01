//! Isolated GC2 EXEC_TX. A lane block is an independently checked attachment.
//! Only its ordinary importing block can publish an accepted link.
mod frontier;
mod rotation;
pub(super) use rotation::Cursor as AnnexCursor;

use super::*;
use kaspa_consensus_core::{
    palw_exec_v2::PalwExecV2Envelope,
    palw_exec_v2_anchor::*,
    palw_execution_lane_v1::palw_execution_span_v1,
    palw_gc2::{
        header::PinnedGc2Header,
        order::{EffectiveAcceptanceOrder, OrderError},
        profile::Gc2Profile,
    },
    palw_state_v2::PalwChainStateV2,
    pow_layer0::{POW_ALGO_ID_PALW_ROUND_V1, is_palw_attempt_algo_id},
};
use std::io::{self, Error, ErrorKind};

fn pending(e: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::WouldBlock, e.to_string())
}
fn invalid(e: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::InvalidData, e.to_string())
}

impl VirtualStateProcessor {
    /// Use only stored, ordinarily accepted links in this bounded walk. Do
    /// not recursively reopen a previous annex while restoring another link.
    fn annex_path(
        &self,
        profile: Gc2Profile,
        mut tip: BlockHash,
        anchor: BlockHash,
        remaining: &mut u32,
    ) -> io::Result<Vec<BlockHash>> {
        let mut path = Vec::new();
        while tip != anchor {
            *remaining = remaining.checked_sub(1).ok_or_else(|| invalid("combined EXEC parent walk exhausted"))?;
            if tip == profile.manifest().bootstrap.block {
                return Err(invalid("EXEC anchor outside retained SecurityParent span"));
            }
            let header = self.headers_store.get_header(tip).map_err(pending)?;
            let link = PinnedGc2Header::read(profile, &header, tip).map_err(|e| pending(format!("{e:?}")))?;
            if self.statuses_store.try_read().ok_or_else(|| pending("status changing"))?.get(tip).map_err(pending)? != StatusUTXOValid
            {
                return Err(pending("annex path not yet accepted"));
            }
            path.push(tip);
            tip = link.declared_security_parent();
        }
        Ok(path)
    }

    /// Both the template adapter and import validation use a disposable
    /// single-parent UTXO execution. No virtual publication or credit update.
    pub(super) fn annex_lane_fold(
        &self,
        stores: &VirtualStores,
        anchor: BlockHash,
        path: &[BlockHash],
        diff: &UtxoDiff,
        bonds: &ActiveBondView,
    ) -> io::Result<(Hash64, Hash64, Hash64, Hash64)> {
        let mut scratch = diff.clone();
        let mut view = bonds.clone();
        for &block in path {
            // Restoring an accepted link calls annex_plan with no live
            // state, so it cannot recursively enter this disposable fold.
            let (delta, _owner) = match self.utxo_diffs_store.get(block) {
                Ok(delta) => (delta, None),
                Err(error @ StoreError::KeyNotFound(_)) => self
                    .replay_gc2_walk_step_v1(&stores.utxo_set, &scratch, block, true)?
                    .ok_or_else(|| pending(error))?,
                Err(error) => return Err(pending(error)),
            };
            scratch.with_diff_in_place(&delta.as_reversed()).map_err(|_| pending("EXEC parent UTXO history"))?;
            if self.dns_params.is_some() {
                view.revert(&self.dns_bond_mutations_for_chain_block(block, &view));
            }
        }
        let owner = self.palw_historical_state_checked_v1(anchor).map_err(pending)?;
        let raw = self.ghostdag_manager.ghostdag(&[anchor]);
        let base = self.utxo_multisets_store.get(anchor).map_err(pending)?;
        let (state, order) =
            self.calculate_virtual_fold_v1(stores, vec![anchor], raw, base, &mut scratch, &view, Some(&owner)).map_err(pending)?;
        let ids = self.calc_accepted_id_merkle_root(state.accepted_tx_ids.iter().copied(), anchor);
        Ok((owner.committed_root(), state.multiset.clone().finalize(), ids, order.ok_or_else(|| pending("missing GC2 order"))?))
    }

    pub(super) fn annex_plan(
        &self,
        profile: Gc2Profile,
        header: &Header,
        payload: &[u8],
        raw: EffectiveAcceptanceOrder,
        live: Option<(&PalwChainStateV2, &VirtualStores, &UtxoDiff, &ActiveBondView)>,
    ) -> io::Result<(EffectiveAcceptanceOrder, Option<PalwExecV2ResolvedV1>)> {
        let (prefix, trailer) = palw_exec_v2_anchor_split(payload).map_err(invalid)?;
        let Some(anchor) = trailer else { return Ok((raw, None)) };
        let daa = header.daa_score;
        let parent = raw.security_parent();
        if !profile.exec_annex_at(daa)
            || !self.palw_exec_v2_active_at(daa)
            || !is_palw_attempt_algo_id(header.pow_algo_id)
            || self.exec_schedule_policy_at(daa).is_none()
            || palw_exec_v2_anchor_split(prefix).map_err(invalid)?.1.is_some()
            || anchor.count as usize != anchor.heads.len()
        {
            return Err(invalid("GC2 PXA2 outside the ordinary GC2 TX contract"));
        }
        let lane = self.palw_execution_lane_at(daa).ok_or_else(|| invalid("no EXEC lane"))?;
        if anchor.heads.len() as u64 > lane.max_per_mergeset {
            return Err(invalid("EXEC lane capacity"));
        }
        let span = lane.schedule_span_daa_at(daa);
        let mut members = Vec::with_capacity(anchor.heads.len());
        let mut remaining = raw.annex_path_budget(profile, anchor.count).ok_or_else(|| invalid("combined EXEC parent limit"))?;
        let _scratch = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(
            8192 + 128 * u64::from(remaining) + 4096 * u64::from(anchor.count),
        )
        .map_err(|_| pending("annex scratch unavailable"))?;
        let mut folds = std::collections::BTreeMap::new();
        for &hash in &anchor.heads {
            let h = self.headers_store.get_header(hash).map_err(pending)?;
            let pinned = PinnedGc2Header::read(profile, &h, hash).map_err(|e| invalid(format!("{e:?}")))?;
            let physical = pinned.declared_security_parent();
            let a = self.headers_store.get_header(physical).map_err(pending)?;
            if h.pow_algo_id != POW_ALGO_ID_PALW_ROUND_V1
                || a.pow_algo_id == POW_ALGO_ID_PALW_ROUND_V1
                || !palw_exec_v2_window_ok(palw_execution_span_v1(a.daa_score, span), palw_execution_span_v1(daa, span))
                || live.is_some_and(|(state, ..)| state.exec_v2_anchored_v1(&hash))
            {
                return Err(invalid("stale, nested or already imported EXEC"));
            }
            let envelope = PalwExecV2Envelope::decode(&h.palw_commitment).map_err(|_| invalid("PXE2 bytes"))?;
            if envelope.anchor != physical || envelope.expected_payload_root(h.hash_merkle_root) != Some(envelope.payload_root) {
                return Err(invalid("PXE2 parent or payload"));
            }
            let permit = envelope.tx_permit.ok_or_else(|| invalid("missing TX permit"))?;
            if let std::collections::btree_map::Entry::Vacant(entry) = folds.entry(physical) {
                let path = self.annex_path(profile, parent, physical, &mut remaining)?;
                let fold =
                    live.map(|(_, stores, diff, bonds)| self.annex_lane_fold(stores, physical, &path, diff, bonds)).transpose()?;
                entry.insert(fold);
            }
            if folds[&physical].is_some_and(|fold| {
                fold != (h.palw_state_root, h.utxo_commitment, h.accepted_id_merkle_root, pinned.effective_order())
            }) {
                return Err(invalid("single-parent EXEC fold mismatch"));
            }
            members.push(PalwExecV2MemberV1 {
                hash,
                key: PalwExecV2MemberKeyV1::Tx { round: permit.round, permit_index: permit.permit_index },
            });
        }
        members.sort();
        let closure = PalwExecV2ClosureV1 { members, dropped: Default::default() };
        let order = raw.with_exec_annex(profile, daa, &anchor, &closure).map_err(|e| match e {
            OrderError::NativeUnavailable => pending("annex owner unavailable"),
            _ => invalid(format!("EXEC closure: {e:?}")),
        })?;
        let mut charges = [0u64; 3];
        let mut count = 0usize;
        for &block in order.blocks() {
            let txs = self.block_transactions_store.get(block).map_err(pending)?;
            let h = self.headers_store.get_header(block).map_err(pending)?;
            if txs.is_empty() || calc_hash_merkle_root(txs.iter()) != h.hash_merkle_root {
                return Err(pending("incomplete annex body"));
            }
            if h.pow_algo_id == POW_ALGO_ID_PALW_ROUND_V1 && palw_exec_v2_anchor_split(&txs[0].payload).map_err(invalid)?.1.is_some() {
                return Err(invalid("nested EXEC anchor"));
            }
            count = count.checked_add(txs.len()).ok_or_else(|| invalid("TX count overflow"))?;
            if count > profile.manifest().history.max_accepted_transactions as usize {
                return Err(invalid("annex transaction limit"));
            }
            for tx in txs.iter() {
                let m = self.transaction_validator.mass_calculator.calc_non_contextual_masses(tx);
                for (sum, add) in charges.iter_mut().zip([m.compute_mass, m.transient_mass, tx.mass()]) {
                    *sum = sum
                        .checked_add(add)
                        .filter(|n| *n <= self.native_redemption_params_v33.max_block_mass)
                        .ok_or_else(|| invalid("combined raw and annex mass"))?;
                }
            }
        }
        Ok((order, Some(PalwExecV2ResolvedV1 { anchor, closure })))
    }

    pub(super) fn annex_permitted(ctx: &UtxoProcessingContext<'_>, resolved: &PalwExecV2ResolvedV1) -> bool {
        ctx.palw_round_verdicts.as_ref().is_some_and(|v| {
            v.scheduled.len() == resolved.closure.members.len()
                && resolved
                    .closure
                    .members
                    .iter()
                    .all(|m| v.permitted.contains(&m.hash) && v.scheduled.iter().any(|r| r.block() == m.hash))
        })
    }
}

impl VirtualStateProcessor {
    /// Only a real attempt asks for attachments. Keep the published virtual
    /// state unchanged so heartbeat, BASE, and EXEC drafts stay annex-free.
    pub(super) fn pick_annex_payload(
        &self,
        profile: Gc2Profile,
        block: &kaspa_consensus_core::block::MutableBlock,
        state: &PalwChainStateV2,
        stores: &VirtualStores,
        warm: &VirtualState,
        bonds: &ActiveBondView,
    ) -> Result<Option<Vec<u8>>, RuleError> {
        let header = &block.header;
        let Some(coinbase) = block.transactions.first() else { return Ok(None) };
        let payload = coinbase.payload.as_slice();
        if !profile.exec_annex_at(header.daa_score)
            || !is_palw_attempt_algo_id(header.pow_algo_id)
            || !matches!(palw_exec_v2_anchor_split(payload), Ok((_, None)))
        {
            return Ok(None);
        }
        let parent = header.gc2_extension.security_parent;
        let Ok(raw) = self.gc2_effective_order(profile, parent, header.direct_parents()) else { return Ok(None) };
        let Some(lane) = self.palw_execution_lane_at(header.daa_score) else { return Ok(None) };
        let Some((limit, hops)) = frontier::trial_bounds(profile.manifest().history, raw.blocks().len(), lane.max_per_mergeset, |count| {
            raw.annex_path_budget(profile, count)
        }) else { return Ok(None) };
        let span = lane.schedule_span_daa_at(header.daa_score);
        let Some(page) = self.annex_frontier(state, profile, parent, hops, header.daa_score, span) else { return Ok(None) };
        let mut tips = page.tips();
        if tips.len() == 0 {
            page.finish(&self.gc2_annex_cursor, 0);
            return Ok(None);
        }
        let fixed = self.annex_body_auth(block, state)?;
        let mut failure = None;
        let reverse = warm.utxo_diff.clone().to_reversed();
        let mut members = Vec::new();
        let mut chosen = None;
        let candidates = tips.by_ref().filter_map(|hash| {
            let h = self.headers_store.get_header(hash).ok()?;
            let e = PalwExecV2Envelope::decode(&h.palw_commitment).ok()?;
            let p = e.tx_permit?;
            let key = PalwExecV2MemberKeyV1::Tx { round: p.round, permit_index: p.permit_index };
            let priority = self.block_transactions_store.get(hash).ok()
                .and_then(|body| exec_tip_selection::limit_batch(e.anchor, &body, profile.manifest().history.max_accepted_transactions));
            Some((PalwExecV2MemberV1 { hash, key }, priority))
        });
        exec_tip_selection::prioritize(candidates, limit, |member| {
            if failure.is_some() { return false; }
            let mut trial = members.clone();
            trial.push(member);
            trial.sort();
            let heads = trial.iter().map(|m| m.hash).collect::<Vec<_>>();
            let closure = PalwExecV2ClosureV1 { members: trial, dropped: Default::default() };
            let Ok(anchor) = PalwExecV2AnchorV1::of_closure(&heads, &closure) else { return false };
            let Ok(bytes) = palw_exec_v2_anchor_append(payload, &anchor) else { return false };
            if self.coinbase_manager.check_payload_len_at(&bytes, true).is_err() {
                return false;
            }
            let Ok((order, Some(_))) = self.annex_plan(profile, header, &bytes, raw.clone(), Some((state, stores, &reverse, bonds)))
            else {
                return false;
            };
            let v = match self.palw_round_verdicts_at_v1(state, &warm.ghostdag_data, header.daa_score, None, Some(&order)) {
                Ok(Some(v)) => v,
                Err(why) if fixed.is_some() => {
                    failure = Some(why.into_rule_error_v1());
                    return false;
                }
                _ => return false,
            };
            if !exec_tip_selection::scheduled_heads(&heads, v.scheduled.iter().map(|row| row.block()), |id| v.permitted.contains(id)) {
                return false;
            }
            if let Some(totals) = fixed {
                match self.annex_auth_fits(totals, &order, &v, state, header.daa_score) {
                    Ok(true) => {}
                    Ok(false) => return false, // Keep the last fitting closure.
                    Err(why) => {
                        failure = Some(why);
                        return false;
                    }
                }
            }
            chosen = Some(bytes);
            members = closure.members;
            true
        });
        if let Some(why) = failure {
            return Err(why);
        }
        page.finish(&self.gc2_annex_cursor, tips.len());
        Ok(chosen)
    }
}
