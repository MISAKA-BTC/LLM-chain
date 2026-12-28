//! Isolated direct-replay reader only. No public admission, registration,
//! notification, spending or commit entry point is provided here.
use super::Consensus;
use crate::model::stores::isolated_recovery_v2::{
    Journal,
    adapter::{Observation, Prefix, Replay, missing},
};
use kaspa_consensus_core::{
    Hash64, api::ConsensusApi, config::genesis::PALW_T12_GENESIS, network::NetworkType,
    pq_accounts::native::recovery_fee::transport_v2::Selected,
};
use std::io;

fn conflict() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "isolated recovery branch identity mismatch")
}

impl Consensus {
    /// The caller holds the *private* writer and independently authenticates
    /// its exact direct-acceptance order, reservations, decisions and owner
    /// credentials. Native chain membership alone never grants these rights.
    pub(crate) fn replay_isolated_owner(
        &self,
        journal: &mut Journal,
        source: &Replay<'_>,
        mut check_writer: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Observation> {
        let params = &self.config.params;
        if params.net.network_type != NetworkType::Devnet || params.genesis.hash == PALW_T12_GENESIS.hash {
            return Err(io::ErrorKind::Unsupported.into());
        }
        check_writer()?;
        let publication = self.pq_publication()?;
        let tip = publication.2;
        if tip != source.tip.hash || tip != source.current.parent() {
            return Err(missing());
        }
        let same_branch = |ancestor: Hash64, child: Hash64| -> io::Result<()> {
            if ancestor == child || self.is_chain_ancestor_of(ancestor, child).map_err(|_| missing())? {
                Ok(())
            } else {
                Err(conflict())
            }
        };
        let direct = |block: Hash64, prefix: &Prefix<'_>| -> io::Result<()> {
            let parent = prefix.parent();
            if self.get_selected_parent_hash(block).map_err(|_| missing())? != parent {
                return Err(conflict());
            }
            // A historical view cannot import an anchor from a later
            // selected block or a sibling, even at equal DAA.
            for (&anchor, row) in prefix.anchors {
                if source.current.anchors.get(&anchor).ok_or_else(missing)? != row {
                    return Err(conflict());
                }
                same_branch(anchor, parent)?;
            }
            Ok(())
        };
        let result = (|| {
            self.read_holder_state(tip, |native, _| {
                if native.state_root() != source.current.native.state_root() {
                    return Err(conflict());
                }
                Ok(())
            })?;
            for (&anchor, &(_, daa)) in source.current.anchors {
                same_branch(anchor, tip)?;
                if self.get_header(anchor).map_err(|_| missing())?.daa_score != daa {
                    return Err(conflict());
                }
            }
            let opening = source.opening.header.hash;
            direct(opening, source.opening.selected)?;
            same_branch(opening, tip)?;
            if let Some(&(at, _)) = source.owners.first() {
                same_branch(opening, at.accepting)?;
            }
            let mut previous = None;
            for row in source.originals {
                direct(row.at.accepting, row.selected)?;
                if let Some(prior) = previous {
                    same_branch(prior, row.at.parent)?;
                }
                previous = Some(row.at.accepting);
            }
            if let Some(last) = previous {
                same_branch(last, tip)?;
            }
            journal.replay_selected_owner(params, &self.services.transaction_validator, source, &mut check_writer)
        })();
        // Recheck even on a read error. A generation change or import
        // invalidates the observation even when the sink hash is unchanged.
        check_writer()?;
        if self.pq_publication()? != publication {
            return Err(missing());
        }
        result
    }
}
