//! One reproducible KEY06 proposal for independently starting resident seats.
//! This changes local preparation, never the network's native admission rules.
use super::*;

pub(super) fn check_origin(elected: Hash64, proposal: Hash64, enrolled: Option<Hash64>) -> io::Result<()> {
    // An already enrolled schedule is binding. Its full bytes, terms and
    // capacity are subsequently checked by proposal_signing_terms.
    if elected == Hash64::default() || proposal == Hash64::default() || proposal != enrolled.unwrap_or(elected) {
        return Err(invalid("ROLE duty proposal changed the elected or previously enrolled origin"));
    }
    Ok(())
}

impl Worker {
    pub(super) fn elected_schedule(
        &self,
        native: &dyn ConsensusApi,
        current: &PalwChainStateV2,
        tip: Hash64,
        round: Hash64,
        elected: Hash64,
        assignment: Hash64,
    ) -> io::Result<(DefaultScheduleProposal, Hash64)> {
        let point = current.last_point().filter(|p| p.block == tip).ok_or(io::ErrorKind::WouldBlock)?;
        let lock = current.tb1_role_key_lock(assignment)?.ok_or(io::ErrorKind::WouldBlock)?;
        let mut result = None;
        let mut prepare = |origin: &PalwChainStateV2| {
            let initial = origin.last_point().filter(|p| p.block == elected).ok_or(io::ErrorKind::WouldBlock)?;
            let selected = origin.tb1_common_role_assignment(round)?.ok_or(io::ErrorKind::WouldBlock)?;
            if result.is_some()
                || selected.block != elected
                || selected.round != round
                || selected.freeze != assignment
                || origin.tb1_role_key_lock(assignment)? != Some(lock)
                || origin.tb1_successor_proposal(assignment)?.is_some()
            {
                return Err(invalid("inconsistent TB1 elected schedule source"));
            }
            let proposal = default_schedule::derive(&self.params, origin, assignment, initial.daa_score)?;
            check_origin(elected, proposal.source_parent, None)?;
            let terms =
                split_contract::proposal_signing_terms(&self.params, current, assignment, point.daa_score, &proposal, Some(origin))?;
            result = Some((proposal, terms));
            Ok(())
        };
        if tip == elected {
            prepare(current)?;
        } else {
            native.palw_tb1_read_schedule_state(tip, elected, &mut prepare)?;
        }
        result.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn later_arrivals_cannot_change_the_origin_before_first_inclusion() {
        let h = Hash64::from_u64_word;
        assert!(check_origin(h(1), h(1), None).is_ok());
        assert!(check_origin(h(1), h(2), None).is_err());
        assert!(check_origin(h(1), h(1), Some(h(2))).is_err());
        assert!(check_origin(h(1), h(2), Some(h(2))).is_ok());
        assert!(check_origin(h(1), Hash64::default(), Some(Hash64::default())).is_err());
    }
}
