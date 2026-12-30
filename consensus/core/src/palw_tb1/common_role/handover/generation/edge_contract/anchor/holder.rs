//! Holder-side observation of a direct start, a key-bound recovery or
//! a successor with a replayed edge booking. No observation grants signing authority.
use super::{ConsensusApi, Hash64, Params, Projection, initial::AcceptedInitial, invalid, stable};
use crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch;
use std::io;

pub(super) enum Evidence {
    Initial(AcceptedInitial, [Hash64; 4]),
    Direct(Edge, [Hash64; 4]),
    Successor(Projection),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Edge {
    pub assignment: Hash64,
    pub generation: u64,
    pub authority: Hash64,
    /// Approved successor profile, distinct from the original G1 contract.
    pub successor_rules: Hash64,
    pub reservation: Hash64,
    pub transaction_id: Hash64,
    pub signed_hash: Hash64,
    pub source_parent: Hash64,
    pub source: Hash64,
    pub source_blue: u64,
    pub source_daa: u64,
    pub accepting_child: Hash64,
    pub accepting_blue: u64,
    pub accepting_daa: u64,
    pub committed_root: Hash64,
    pub tip: Hash64,
    pub state_root: Hash64,
    pub import_epoch: u64,
    pub publication: u64,
}

impl Evidence {
    fn edge(&self, rules: Hash64, import_epoch: u64, publication: u64) -> io::Result<Edge> {
        Ok(match self {
            Self::Direct(edge, _) => {
                if (edge.successor_rules, edge.import_epoch, edge.publication) != (rules, import_epoch, publication) {
                    return Err(invalid());
                }
                *edge
            }
            Self::Initial(r, _) => {
                let s = r.selected;
                Edge {
                    assignment: s.assignment,
                    generation: s.generation,
                    authority: s.authority,
                    successor_rules: rules,
                    reservation: s.reservation,
                    transaction_id: r.transaction_id,
                    signed_hash: r.signed_hash,
                    source_parent: s.recovery_parent,
                    source: s.recovery_block,
                    source_blue: s.recovery_blue,
                    source_daa: s.recovery_daa,
                    accepting_child: r.accepting_child,
                    accepting_blue: r.accepting_blue,
                    accepting_daa: r.accepting_daa,
                    committed_root: r.recovery_committed_root,
                    tip: s.state_block,
                    state_root: s.state_root,
                    import_epoch,
                    publication,
                }
            }
            Self::Successor(p) => {
                let r = p.receipt();
                let s = r.selected;
                if s.rules_id != rules || p.import_epoch != Some(import_epoch) {
                    return Err(invalid());
                }
                Edge {
                    assignment: s.assignment,
                    generation: s.generation,
                    authority: s.authority,
                    successor_rules: rules,
                    reservation: s.reservation,
                    transaction_id: r.transaction_id,
                    signed_hash: r.signed_hash,
                    source_parent: s.handover_parent,
                    source: s.handover_block,
                    source_blue: s.handover_blue,
                    source_daa: s.handover_daa,
                    accepting_child: r.accepting_child,
                    accepting_blue: r.accepting_blue,
                    accepting_daa: r.accepting_daa,
                    committed_root: r.handover_committed_root,
                    tip: s.state_block,
                    state_root: s.state_root,
                    import_epoch,
                    publication,
                }
            }
        })
    }
}

pub struct Selected {
    edge: Edge,
    evidence: Evidence,
}

impl Selected {
    pub fn edge(&self) -> &Edge {
        &self.edge
    }

    pub fn initial(&self) -> Option<(&AcceptedInitial, &[Hash64; 4])> {
        match &self.evidence {
            Evidence::Initial(receipt, keys) => Some((receipt, keys)),
            Evidence::Direct(..) | Evidence::Successor(_) => None,
        }
    }

    pub fn successor(&self) -> Option<&Projection> {
        match &self.evidence {
            Evidence::Initial(..) | Evidence::Direct(..) => None,
            Evidence::Successor(p) => Some(p),
        }
    }

    /// A direct G1 uses independent paid cycles. Only a replayed successor
    /// supplies a booking to the round worker. Validate before separating
    /// these variants so a missing current G1 can never select older cuts.
    pub fn checked_schedule(self, native: &dyn ConsensusApi, epoch: &CommonVssEpoch, tip: Hash64, import: u64)
        -> io::Result<Option<Projection>>
    {
        if self.edge.tip != tip || self.edge.import_epoch != import {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.check_view(native, epoch)?;
        Ok(match self.evidence {
            Evidence::Initial(..) | Evidence::Direct(..) => None,
            Evidence::Successor(projection) => Some(projection),
        })
    }

    /// Direct activation is the start carrier, after all four registrations.
    /// A recovery activates on the last subsequent owner key.
    pub fn check_view(&self, native: &dyn ConsensusApi, epoch: &CommonVssEpoch) -> io::Result<()> {
        let e = &self.edge;
        check_view(native, e.tip, e.import_epoch, e.publication)?;
        let (authority_block, keys) = match &self.evidence {
            Evidence::Direct(_, registrations) => {
                if !direct_activation(e.source, epoch.activated_at, registrations, &epoch.key_blocks) {
                    return Err(invalid());
                }
                (e.source, None)
            }
            Evidence::Initial(_, keys) => (e.source, Some(keys)),
            Evidence::Successor(p) => (p.receipt().selected.certificate_block, None),
        };
        if epoch.direct_initial() != matches!(&self.evidence, Evidence::Direct(..))
            || epoch.assignment != e.assignment
            || epoch.epoch_number != e.generation
            || epoch.authority_id != Some(e.authority)
            || epoch.authority_block() != Some(authority_block)
            || !activation_matches(e.source, epoch.activated_at, keys, &epoch.key_blocks)
        {
            return Err(invalid());
        }
        let current = super::initial::at(native, e.tip, e.tip, |state| {
            if state.state_root() != e.state_root {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let selected = CommonVssEpoch::from_state(state)?.ok_or(io::ErrorKind::WouldBlock)?;
            if selected.direct_initial() != epoch.direct_initial()
                || selected.assignment != epoch.assignment
                || selected.epoch_number != epoch.epoch_number
                || selected.activated_at != epoch.activated_at
                || selected.key_blocks != epoch.key_blocks
                || selected.keys != epoch.keys
                || selected.channels != epoch.channels
                || selected.authority_id != epoch.authority_id
                || selected.authority_block() != epoch.authority_block()
                || selected.capacity_policy != epoch.capacity_policy
                || borsh::to_vec(&selected.plan)? != borsh::to_vec(&epoch.plan)?
            {
                return Err(invalid());
            }
            Ok(())
        });
        check_view(native, e.tip, e.import_epoch, e.publication)?;
        current
    }
}

fn direct_activation(source: Hash64, activated: Hash64, registrations: &[Hash64; 4], actual: &[Hash64; 4]) -> bool {
    activated == source && source != Hash64::default() && registrations == actual
        && actual.iter().enumerate().all(|(i, key)| *key != source && *key != Hash64::default() && !actual[..i].contains(key))
}

fn activation_matches(source: Hash64, activated: Hash64, initial: Option<&[Hash64; 4]>, actual: &[Hash64; 4]) -> bool {
    match initial {
        Some(keys) => actual == keys && activated != source && keys.contains(&activated),
        None => activated == source,
    }
}

fn unchanged(before: (u64, u64), after: (u64, Option<u64>)) -> io::Result<()> {
    if (before.0, Some(before.1)) != after {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

fn check_view(native: &dyn ConsensusApi, tip: Hash64, import: u64, publication: u64) -> io::Result<()> {
    unchanged((import, publication), (stable(native, tip)?, native.palw_producer_read_generation_v1()))
}

/// Use the native session's own Params. None means the signed duty predates
/// selected-edge service. Missing current evidence is never a legacy fallback.
pub fn read(params: &Params, native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64) -> io::Result<Option<Selected>> {
    let Some(rules) = params.palw_tb1_generation.filter(|r| r.edge_commitments.is_some()) else { return Ok(None) };
    if params.uses_genesis_contract() {
        rules.check_public_successor(params).map_err(io::Error::other)?;
    }
    let publication = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let import = stable(native, tip)?;
    let result = super::read_selected(params, native, tip, assignment, true);
    check_view(native, tip, import, publication)?;
    let Some(evidence) = result? else { return Ok(None) };
    let edge = evidence.edge(rules.id(), import, publication)?;
    if edge.tip != tip || edge.assignment != assignment {
        return Err(invalid());
    }
    Ok(Some(Selected { edge, evidence }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_key_activation_never_substitutes_for_an_accepted_handover() {
        let h = Hash64::from_u64_word;
        let keys = [h(2), h(3), h(4), h(5)];
        assert!(activation_matches(h(1), h(5), Some(&keys), &keys));
        assert!(!activation_matches(h(1), h(1), Some(&keys), &keys));
        let mut swapped = keys;
        swapped.swap(0, 1);
        assert!(!activation_matches(h(1), h(5), Some(&keys), &swapped));
        assert!(activation_matches(h(6), h(6), None, &keys));
        assert!(!activation_matches(h(6), h(5), None, &keys));
    }

    #[test]
    fn direct_start_never_activates_on_a_registration_or_a_reordered_roster() {
        let h = |n| Hash64::from_bytes([n; 64]);
        let keys = [h(1), h(2), h(3), h(4)];
        assert!(direct_activation(h(5), h(5), &keys, &keys));
        assert!(!direct_activation(h(5), h(4), &keys, &keys));
        assert!(!direct_activation(h(4), h(4), &keys, &keys));
        let reordered = [h(2), h(1), h(3), h(4)];
        assert!(!direct_activation(h(5), h(5), &keys, &reordered));
        let duplicate = [h(1), h(1), h(3), h(4)];
        assert!(!direct_activation(h(5), h(5), &duplicate, &duplicate));
    }

    #[test]
    fn same_tip_reimport_or_publication_change_invalidates_either_epoch() {
        assert!(unchanged((2, 7), (2, Some(7))).is_ok());
        for now in [(3, Some(7)), (2, Some(8)), (2, None)] {
            assert_eq!(unchanged((2, 7), now).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
    }
}
