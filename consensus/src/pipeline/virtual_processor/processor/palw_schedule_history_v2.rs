//! Checked post-state access for signed scheduling/economic anchors.
//! A child-owned parent reader is not a post-state reader for that child.
use super::*;
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
use std::io;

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

    pub(crate) fn palw_read_schedule_state_checked_v2(
        &self,
        tip: Hash64,
        block: Hash64,
        visit: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        self.gc2_checked_history_read_v1(|| {
            if !self.gc2_is_chain_ancestor_inner_checked_v1(block, tip)? {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "scheduling anchor is outside accepted selected history"));
            }
            let owner = if block == tip {
                self.palw_historical_state_checked_v1(block)?
            } else if self.schedule_anchor_uses_gc2(block)? {
                // The checked ancestor lookup above already left the direct
                // child in the resumable GC2 walk. A full RPC fork delta can
                // exceed one history slice even for this single successor.
                let child = self.gc2_schedule_child_v2(block, tip)?
                    .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "selected schedule successor unavailable"))?;
                self.palw_historical_parent_checked_v1(&child)?
            } else {
                // Before activation the direct successor can be either a
                // legacy block or the very first GC2 block. Keep both checks.
                // The accepted successor commits the requested post-state.
                // Never pass block itself to the parent reader (off by one).
                let path = self.gc2_reader_delta_v1(None, block, tip, Some(1))?;
                if !path.removed.is_empty() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "scheduling history left the requested ancestor"));
                }
                let mut child = None;
                let mut legacy = false;
                for accepted in path.added.iter().copied() {
                    let header = self.headers_store.get_header(accepted).map_err(crate::consensus::reader_store_io_error)?;
                    if header.version != kaspa_consensus_core::header::GC2_HEADER_VERSION
                        && self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score).is_none()
                    {
                        legacy |= self.gc2_security_parent_inner_checked_v1(accepted)? == block;
                        continue;
                    }
                    let link = self.gc2_accepted_link_inner_checked_v1(accepted)?;
                    if link.parent() == block {
                        if child.replace(link).is_some() {
                            return Err(io::Error::new(io::ErrorKind::InvalidData, "scheduling source has two selected successors"));
                        }
                    }
                }
                if let Some(child) = child {
                    self.palw_historical_parent_checked_v1(&child)?
                } else if legacy {
                    // Legacy semantics have no GC2 parent commitment; still
                    // require a restored ordinarily accepted post-state/root.
                    self.palw_historical_state_checked_v1(block)?
                } else {
                    return Err(io::Error::new(io::ErrorKind::WouldBlock, "accepted successor commitment unavailable"));
                }
            };
            if owner.block() != block || owner.state().last_point().map(|p| p.block) != Some(block) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "scheduling post-state differs from signed anchor"));
            }
            let result = visit(owner.state());
            self.check_palw_historical_state_v1(&owner)?;
            result
        })
    }
}
