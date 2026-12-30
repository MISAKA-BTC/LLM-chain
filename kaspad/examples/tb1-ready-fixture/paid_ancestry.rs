//! Ordinary paid Final evidence, read exclusively from the selected Final state.
//! A step records the authorization block, not the later cohort start block.
use super::{Hash64, PalwChainStateV2, Params};
use kaspa_consensus_core::palw_tb1::{
    common_role::handover::{authorization::Statement, restart::ledger},
    rebootstrap::RecoveryPurpose,
    vss_public::successor_ready::{CommonVssEpoch, common_round_ref},
};
use std::{collections::HashSet, io};

const MAX_EDGES: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cohort {
    assignment: Hash64,
    authority: Hash64,
    generation: u64,
    block: Hash64,
}

impl Cohort {
    fn from_epoch(epoch: &CommonVssEpoch) -> io::Result<Self> {
        Ok(Self {
            assignment: epoch.assignment,
            authority: epoch.authority_id.ok_or_else(invalid)?,
            generation: epoch.epoch_number,
            block: epoch.authority_block().ok_or_else(invalid)?,
        })
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Edge {
    assignment: Hash64,
    authority: Hash64,
    generation: u64,
    pub(super) predecessor: Hash64,
    parent_assignment: Hash64,
    block: Hash64,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected paid cohort ancestry")
}

// Never infer a missing handover from an epoch number. Return at most the
// last 64 verified edges, without claiming an earlier prefix was audited.
fn collect(
    mut child: Cohort,
    initial: Cohort,
    mut read: impl FnMut(Hash64) -> io::Result<(Cohort, Cohort)>,
) -> io::Result<Vec<Edge>> {
    let mut assignments = HashSet::new();
    let mut authorities = HashSet::new();
    let mut blocks = HashSet::new();
    let mut edges = Vec::new();
    loop {
        if child.generation == 0 || [child.assignment, child.authority, child.block].contains(&Hash64::default())
            || !assignments.insert(child.assignment) || !authorities.insert(child.authority) || !blocks.insert(child.block)
        {
            return Err(invalid());
        }
        if child.generation == 1 {
            if child != initial { return Err(invalid()); }
            break;
        }
        if child.assignment == initial.assignment || child.authority == initial.authority || child.block == initial.block {
            return Err(invalid());
        }
        if edges.len() == MAX_EDGES { break; }
        let (certified, parent) = read(child.assignment)?;
        if certified != child || parent.generation.checked_add(1) != Some(child.generation) {
            return Err(invalid());
        }
        edges.push(Edge {
            assignment: child.assignment,
            authority: child.authority,
            generation: child.generation,
            predecessor: parent.authority,
            parent_assignment: parent.assignment,
            block: child.block,
        });
        child = parent;
    }
    Ok(edges)
}

pub(super) fn selected(params: &Params, state: &PalwChainStateV2, epoch: &CommonVssEpoch) -> io::Result<Vec<Edge>> {
    let origin = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
    if origin.terms.genesis != params.genesis.hash || origin.terms.generation != 1 {
        return Err(invalid());
    }
    let assignment = origin.terms.assignment();
    if state.tb1_common_handover(common_round_ref(assignment, RecoveryPurpose::Role))?.is_some() {
        return Err(invalid());
    }
    let initial = Cohort {
        assignment,
        authority: state.tb1_cohort_authority(assignment)?.ok_or_else(invalid)?,
        generation: origin.terms.generation,
        block: origin.block,
    };
    collect(Cohort::from_epoch(epoch)?, initial, |assignment| {
        let round = common_round_ref(assignment, RecoveryPurpose::Role);
        let (statement, _) = Statement::audit_handover(params, state, round)?;
        let source = CommonVssEpoch::for_role_round(state, statement.role_round)?.ok_or_else(invalid)?;
        let parent = Cohort::from_epoch(&source)?;
        let [id, authority, block] = state.tb1_cohort_successor(parent.authority)?.ok_or_else(invalid)?;
        if (statement.parent_assignment, statement.parent_authority) != (parent.assignment, parent.authority)
            || (statement.freeze, statement.id()) != (id, authority)
        {
            return Err(invalid());
        }
        // Where the original contract retained a start record, the very same
        // certificate must have been consumed at this handover. This check
        // alone does not establish an emergency start.
        if state.tb1_generation_decision(id)?.is_some_and(|decision| decision.restart_enabled()) {
            let record = state.tb1_restart_record(ledger::consumption_key(&statement))?.ok_or_else(invalid)?;
            let start = state.tb1_common_handover(round)?.ok_or_else(invalid)?;
            if (record.assignment, record.authority, record.certified_block) != (id, authority, block)
                || record.consumed_block == Hash64::default() || record.consumed_block != start.block
            {
                return Err(invalid());
            }
        }
        Ok((Cohort { assignment: id, authority, generation: statement.generation, block }, parent))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cohort(n: u64) -> Cohort {
        Cohort {
            assignment: Hash64::from_u64_word(n),
            authority: Hash64::from_u64_word(n + 100),
            generation: n,
            block: Hash64::from_u64_word(n + 200),
        }
    }

    #[test]
    fn initial_is_empty_and_each_intervening_authorization_is_reported_newest_first() {
        assert!(collect(cohort(1), cohort(1), |_| unreachable!()).unwrap().is_empty());
        let mut generation = 5;
        let edges = collect(cohort(5), cohort(1), |id| {
            assert_eq!(id, cohort(generation).assignment);
            generation -= 1;
            Ok((cohort(generation + 1), cohort(generation)))
        }).unwrap();
        assert_eq!(edges.len(), 4);
        for (edge, n) in edges.iter().zip((2..=5).rev()) {
            let (child, parent) = (cohort(n), cohort(n - 1));
            assert_eq!(serde_json::to_value(edge).unwrap(), serde_json::json!({
                "assignment":child.assignment, "authority":child.authority, "generation":n,
                "predecessor":parent.authority, "parentAssignment":parent.assignment, "block":child.block,
            }));
        }
    }

    #[test]
    fn missing_swapped_or_discontinuous_ancestry_is_rejected() {
        let current = cohort(3);
        assert!(collect(current, cohort(1), |_| Err(invalid())).is_err());
        assert!(collect(cohort(1), cohort(2), |_| unreachable!()).is_err());
        for changed in [
            Cohort { assignment: cohort(4).assignment, ..current },
            Cohort { authority: cohort(4).authority, ..current },
            Cohort { generation: 4, ..current },
            Cohort { block: cohort(4).block, ..current },
        ] {
            assert!(collect(current, cohort(1), |_| Ok((changed, cohort(2)))).is_err());
        }
        for parent in [
            cohort(1),
            Cohort { assignment: current.assignment, ..cohort(2) },
            Cohort { authority: current.authority, ..cohort(2) },
            Cohort { block: current.block, ..cohort(2) },
            Cohort { block: Hash64::default(), ..cohort(2) },
        ] {
            let mut calls = 0;
            assert!(collect(current, cohort(1), |_| {
                calls += 1;
                Ok((current, parent))
            }).is_err());
            assert_eq!(calls, 1);
        }
    }

    #[test]
    fn audit_never_claims_or_reads_a_sixty_fifth_edge() {
        let mut n = 66;
        let edges = collect(cohort(n), cohort(1), |_| {
            assert!(n > 2);
            n -= 1;
            Ok((cohort(n + 1), cohort(n)))
        }).unwrap();
        assert_eq!(edges.len(), 64);
        assert_eq!(edges.last().unwrap().predecessor, cohort(2).authority);
    }
}
