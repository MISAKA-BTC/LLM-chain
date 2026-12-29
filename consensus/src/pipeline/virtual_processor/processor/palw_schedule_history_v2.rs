//! Checked post-state access for signed scheduling/economic anchors.
//! A child-owned parent reader is not a post-state reader for that child.
use super::*;
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
use std::io;

/// Leave the final parent check for the next turn when the ancestry
/// slice used its last read on the endpoint. A completed route remains
/// cached, so the next lookup can spend its first read on the child.
fn legacy_successor(
    distance: Option<u64>, successor: Option<Hash64>, remaining: u32,
) -> io::Result<Hash64> {
    let Some(child) = successor.filter(|_| distance.is_some_and(|n| n > 0)) else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "schedule history lacks a direct descendant"));
    };
    if remaining == 0 {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, super::gc2_history_checked_v1::HistoricalPathTooLong));
    }
    Ok(child)
}

impl VirtualStateProcessor {
    /// Called inside a checked history read. Only a fully authenticated
    /// direct child can bind a scheduled post-state or a payout edge.
    pub(crate) fn gc2_schedule_child_v2(
        &self, block: Hash64, tip: Hash64,
    ) -> io::Result<Option<kaspa_consensus_core::palw_gc2::header::Gc2AcceptedLink>> {
        let Some(path) = self.gc2_checked_child_on_path_v1(block, tip)? else { return Ok(None) };
        let child = path.child();
        if path.tip() != tip || path.anchor().block() != block || child.parent() != block
            || child.profile() != path.anchor().profile() || child.block() == block
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid selected schedule successor"));
        }
        Ok(Some(child))
    }

    fn schedule_anchor_uses_gc2(&self, block: Hash64) -> io::Result<bool> {
        let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile() else { return Ok(false) };
        let header = self.headers_store.get_header(block).map_err(crate::consensus::reader_store_io_error)?;
        super::gc2_history_checked_v1::check_history_header_v1(&header, block)?;
        let active = profile.active_at(header.daa_score);
        if !active && header.version == kaspa_consensus_core::header::GC2_HEADER_VERSION {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "GC2 schedule anchor precedes activation"));
        }
        Ok(active)
    }

    pub(crate) fn market_payment_v1(
        &self, tip: Hash64, block: Hash64, parent: Hash64, order: Hash64,
        leg: kaspa_consensus_core::palw_state_v2::moe3_order::batch::settlement::Leg,
    ) -> io::Result<(
        kaspa_consensus_core::palw_state_v2::moe3_order::batch::settlement::Payment,
        kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2,
    )> {
        use kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2;
        use io::ErrorKind::{InvalidData, Unsupported, WouldBlock};
        let params = &self.native_redemption_params_v33;
        let mut result = None;
        self.palw_read_schedule_state_checked_v2(tip, block, &mut |state| {
            let daa = state.last_point().ok_or(InvalidData)?.daa_score;
            let limits = params.palw_tx_profile_at(daa).ok_or(Unsupported)?.market;
            let gc2 = params.isolated_gc2_profile_at(daa).ok_or(Unsupported)?;
            let book = params.palw_market_book_at(daa).ok_or(Unsupported)?;
            state.check_gc2_configured_state(params)?;
            if !limits.valid() || result.is_some() || state.gc2_consensus_fault_receipt(gc2.id())?.is_some() {
                return Err(InvalidData.into());
            }
            let opening = PalwCommittedOpeningV2::of(state, params).ok_or(InvalidData)?;
            let started = std::time::Instant::now();
            let delta = self.palw_state_v2_store.try_read().ok_or(WouldBlock)?
                .market_delta_v1(block, opening.inner_root, limits.max_io_bytes.min(limits.max_ram_bytes / 2), limits.max_ram_bytes / 2)
                .map_err(crate::consensus::reader_store_io_error)?;
            let expired = || started.elapsed() > std::time::Duration::from_millis(limits.max_replay_millis);
            if delta.entries.len() as u64 > limits.max_replay_ops || expired() {
                return Err(WouldBlock.into());
            }
            let payment = state.market_payment_origin(book, parent, &delta, order, leg)
                .map_err(|_| io::Error::new(InvalidData, "market payment lacks a unique selected origin"))?;
            if expired() { return Err(WouldBlock.into()); }
            result = Some((payment, opening));
            Ok(())
        })?;
        result.ok_or_else(|| WouldBlock.into())
    }

    pub(crate) fn palw_read_schedule_state_checked_v2(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        self.palw_read_schedule_with_successor_v2(tip, block, &mut |state, _| visit(state))
    }

    /// Report the checked immediate child from the very same history walk.
    /// A successful visit is provisional until the owner and epoch checks finish.
    pub(crate) fn palw_read_schedule_with_successor_v2(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2, Option<Hash64>) -> io::Result<()>,
    ) -> io::Result<()> {
        self.gc2_checked_history_read_v1(|| {
            let mut successor = None;
            let legacy = block != tip && !self.schedule_anchor_uses_gc2(block)?;
            // Mixed history is checked once by the budgeted route below.
            // The ordinary pre-activation chain still needs its own check.
            if (!legacy || !self.schedule_anchor_uses_gc2(tip)?)
                && !self.gc2_is_chain_ancestor_inner_checked_v1(block, tip)?
            {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "scheduling anchor is outside accepted selected history"));
            }
            let owner = if block == tip {
                self.palw_historical_state_checked_v1(block)?
            } else if !legacy {
                // The checked ancestor lookup above already left the direct
                // child in the resumable GC2 walk. A full RPC fork delta can
                // exceed one history slice even for this single successor.
                let child = self.gc2_schedule_child_v2(block, tip)?
                    .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "selected schedule successor unavailable"))?;
                successor = Some(child.block());
                self.palw_historical_parent_checked_v1(&child)?
            } else {
                // Before activation the direct successor can be either a
                // legacy block or the very first GC2 block. Keep both checks.
                // The accepted successor commits the requested post-state.
                // Never pass block itself to the parent reader (off by one).
                let accepted = if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile() {
                    let view = self.palw_historical_view_checked_v1()?;
                    let mut remaining = profile.manifest().history.max_parent_reads;
                    let route = self.gc2_route_budget_v1(profile, block, tip, false, view, &mut remaining)?;
                    legacy_successor(route.distance, route.successor, remaining)?
                } else {
                    let path = self.gc2_reader_delta_v1(None, block, tip, Some(1))?;
                    if !path.removed.is_empty() || path.added.len() != 1 {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "scheduling history left the requested ancestor"));
                    }
                    path.added[0]
                };
                successor = Some(accepted);
                let header = self.headers_store.get_header(accepted).map_err(crate::consensus::reader_store_io_error)?;
                super::gc2_history_checked_v1::check_history_header_v1(&header, accepted)?;
                if header.version != kaspa_consensus_core::header::GC2_HEADER_VERSION
                    && self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score).is_none()
                {
                    if self.gc2_security_parent_inner_checked_v1(accepted)? != block {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "legacy schedule successor changed its parent"));
                    }
                    self.palw_historical_state_checked_v1(block)?
                } else {
                    let child = self.gc2_accepted_link_inner_checked_v1(accepted)?;
                    if child.block() != accepted || child.parent() != block {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "accepted schedule successor changed its parent"));
                    }
                    self.palw_historical_parent_checked_v1(&child)?
                }
            };
            if owner.block() != block || owner.state().last_point().map(|p| p.block) != Some(block) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "scheduling post-state differs from signed anchor"));
            }
            let result = visit(owner.state(), successor);
            self.check_palw_historical_state_v1(&owner)?;
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_schedule_reopens_only_a_completed_route_with_parent_budget() {
        let id = Hash64::from_u64_word(2);
        for (distance, child) in [(None, Some(id)), (Some(0), Some(id)), (Some(1), None)] {
            assert_eq!(legacy_successor(distance, child, 1).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
        let held = legacy_successor(Some(900), Some(id), 0).unwrap_err();
        assert!(held.get_ref().unwrap().is::<super::super::gc2_history_checked_v1::HistoricalPathTooLong>());
        assert_eq!(legacy_successor(Some(900), Some(id), 1).unwrap(), id);
    }
}
