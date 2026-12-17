//! Checked post-state access for signed scheduling/economic anchors.
//! A child-owned parent reader is not a post-state reader for that child.
use super::*;
use kaspa_consensus_core::palw_state_v2::PalwChainStateV2;
use std::io;

impl VirtualStateProcessor {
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
            } else {
                // The accepted successor commits the requested post-state.
                // Never pass block itself to the parent reader (off by one).
                let path = self.gc2_chain_path_checked_v1(block, tip, false)?;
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
