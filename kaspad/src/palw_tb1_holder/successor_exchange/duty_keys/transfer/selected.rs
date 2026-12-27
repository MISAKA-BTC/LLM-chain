//! Derive a single public route from the selected ledger. No mounted
//! exchange is accessed while a consensus read session is held.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Seat {
    parent: Hash64,
    pub(super) authority: Hash64,
    assignment: Hash64,
    generation: u16,
    seat: u8,
}

impl Seat {
    pub(super) fn matches(&self, i: &Intent) -> bool {
        self.parent == i.parent_assignment
            && self.authority == i.parent_authority
            && self.assignment == i.assignment
            && self.generation == i.generation
            && self.seat == i.seat
    }
}

pub(super) enum Target {
    Enrollment(u16, Box<intent::Statement>),
    Elected(Seat),
}

impl Authority {
    fn selected(&self, native: &dyn ConsensusApi, tip: Hash64, import: u64) -> io::Result<Option<Target>> {
        let worker = &self.worker;
        let grant = &self.grant;
        let daa = native.get_virtual_daa_score();
        if !(worker.terms.not_before_daa..grant.expires_daa).contains(&daa) || !worker.staged_scope(daa) {
            return Ok(None);
        }
        let candidate = native.palw_tb1_candidate_clock(tip)?.1;
        if candidate >= grant.expires_daa {
            return Ok(None);
        }
        let mut called = false;
        let mut result = None;
        let mut before_freeze = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            called = true;
            let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Ok(()) };
            let Some(authority) = epoch.authority_id else { return Ok(()) };
            let round = epoch.round_ref(RecoveryPurpose::Role);
            let Some(selected) = state.tb1_common_role_assignment(round)? else {
                before_freeze = state.tb1_common_role_freeze(round)?.is_none();
                return Ok(());
            };
            if selected.round != round
                || state.tb1_cohort_authority(epoch.assignment)? != Some(authority)
                || state.tb1_cohort_successor(authority)?.is_some()
            {
                return Ok(());
            }
            let mut seats = selected.seats.iter().enumerate().filter(|(_, s)| {
                state.bond(&s.bond).is_some_and(|b| b.operator_id == s.operator && b.pubkey.as_slice() == worker.keys[0])
            });
            let Some((seat, entry)) = seats.next() else { return Ok(()) };
            if seats.next().is_some()
                || entry.operator != grant.operator
                || entry.bond != grant.bond
                || state.tb1_common_duty_keys(selected.freeze, seat as u8)?.is_some()
            {
                return Ok(());
            }
            let Some(generation) = worker
                .permitted_generation(state, epoch.assignment)?
                .and_then(|n| n.checked_add(1))
                .filter(|n| (grant.first_successor..=grant.last_successor).contains(n))
            else {
                return Ok(());
            };
            worker.check_generation(state, epoch.assignment, selected.freeze, selected.block)?;
            worker.check_duty(state, selected.freeze, seat, daa)?;
            Worker::binding_open(worker.binding_end(state, &epoch)?, daa, candidate)?;
            result = Some(Target::Elected(Seat {
                parent: epoch.assignment,
                authority,
                assignment: selected.freeze,
                generation,
                seat: seat as u8,
            }));
            Ok(())
        })?;
        if !called {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if before_freeze && let Some(plan) = worker.enrollment(native, tip, import)? {
            if &plan.grant != grant {
                return Err(invalid("changed enrollment mandate"));
            }
            return Ok(Some(Target::Enrollment(plan.generation, Box::new(plan.statement))));
        }
        Ok(result)
    }

    pub(super) fn view(&self, native: &dyn ConsensusApi, check: Option<&Batch>) -> io::Result<Option<Target>> {
        self.check()?;
        if native.is_consensus_in_transitional_ibd_state() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let tip = native.get_sink();
        let import = native.pruning_import_status().map_err(io::Error::other)?.0.epoch;
        handover_votes::current(native, tip, import)?;
        let target = self.selected(native, tip, import)?;
        if let Some(batch) = check {
            match (&target, &batch.target, &batch.binding) {
                (Some(Target::Enrollment(a, new)), Target::Enrollment(b, old), None) if a == b && new.id() == old.id() => {
                    if let Some(reply) = batch.reply.as_deref() {
                        let candidate = native.palw_tb1_candidate_clock(tip)?;
                        let mut validated = false;
                        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                            if validated || state.last_point().is_none_or(|p| p.block != tip) {
                                return Err(io::ErrorKind::WouldBlock.into());
                            }
                            intent::review_packet(&self.worker.params, state, candidate.0, candidate.1, reply)?;
                            validated = true;
                            Ok(())
                        })?;
                        if !validated || native.palw_tb1_candidate_clock(tip)? != candidate {
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                    }
                }
                (Some(Target::Elected(a)), Target::Elected(b), Some((item, _))) if a == b && a.matches(item) => {
                    let proposal: DefaultScheduleProposal = borsh::from_slice(&item.proposal)?;
                    let candidate = native.palw_tb1_candidate_clock(tip)?.1;
                    let mut opened = false;
                    let mut checked = false;
                    native.palw_tb1_read_schedule_state(tip, proposal.source_parent, &mut |source| {
                        if opened {
                            return Err(invalid("duplicate KEY06 transfer origin"));
                        }
                        opened = true;
                        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                            if checked || state.last_point().is_none_or(|p| p.block != tip) {
                                return Err(io::ErrorKind::WouldBlock.into());
                            }
                            self.worker.check_live(native, state, item, Some(&proposal), source, Some(candidate))?;
                            checked = true;
                            Ok(())
                        })
                    })?;
                    if !checked || native.palw_tb1_candidate_clock(tip)?.1 != candidate {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    if let Some(reply) = batch.reply.as_deref()
                        && !native.palw_tb1_check_duty_key_packet(tip, item.assignment, item.seat, reply)?
                    {
                        return Err(invalid("owner response differs from selected KEY06 contract"));
                    }
                }
                _ => return Err(io::ErrorKind::WouldBlock.into()),
            }
        }
        handover_votes::current(native, tip, import)?;
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_cannot_follow_another_branch_or_seat() {
        let h = Hash64::from_u64_word;
        let target = Seat { parent: h(1), authority: h(2), assignment: h(3), generation: 4, seat: 1 };
        let item = Intent {
            parent_assignment: h(1),
            parent_authority: h(2),
            assignment: h(3),
            generation: 4,
            seat: 1,
            terms: h(4),
            proposal: vec![],
        };
        assert!(target.matches(&item));
        for other in [
            Seat { authority: h(5), ..target },
            Seat { assignment: h(6), ..target },
            Seat { parent: h(7), ..target },
            Seat { generation: 5, ..target },
            Seat { seat: 0, ..target },
        ] {
            assert!(!other.matches(&item));
        }
    }
}

#[cfg(test)]
impl Seat {
    pub(super) fn fixture(i: &Intent) -> Self {
        Self {
            parent: i.parent_assignment,
            authority: i.parent_authority,
            assignment: i.assignment,
            generation: i.generation,
            seat: i.seat,
        }
    }
}
