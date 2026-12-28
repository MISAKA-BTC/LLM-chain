//! A V4 worker can service the selected successor before activation.
//! Neither the current tip nor the handover block can replace its anchor.
use super::*;
use kaspa_consensus_core::{
    palw_fast_final600::cycle::certified::{self, CertifiedRole},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{rebootstrap::RecoveryPurpose, vss_public::successor_ready::CommonVssEpoch},
};

pub(super) type Target = (u64, Hash64, Hash64, u64, usize, Option<Hash64>);

/// The peer names only an assignment to look up, never a grant to sign.
/// Collectors only revisit their own previously reserved seat-zero grants.
#[derive(Clone, Copy)]
pub(super) enum Request {
    Poll { fresh: bool },
    Reply { assignment: Hash64, fresh: bool },
    Collect,
}

/// Volatile scheduling hints. The native state supplies both assignments
/// anew, and no request may select anything outside that set.
#[derive(Default)]
pub(super) struct Turns {
    polled: Option<Hash64>,
    collected: Option<Hash64>,
    previous_exchange: Option<(u64, Hash64)>,
}

impl Turns {
    pub(super) fn order(&mut self, request: Request, targets: &mut [Target]) {
        let last = match request {
            Request::Poll { .. } => &mut self.polled,
            Request::Collect => &mut self.collected,
            Request::Reply { .. } => return,
        };
        if let [first, second] = targets {
            if Some(first.2) == *last {
                std::mem::swap(first, second);
            }
        }
        // Rotate the first probe even when a wait or a failed view
        // check prevents that source from producing a draft.
        *last = targets.first().map(|target| target.2);
    }

    pub(super) fn clear_exchange(&mut self) {
        self.previous_exchange = None;
    }

    pub(super) fn exchange(&mut self, epoch: u64, lease: Hash64, certified: bool) -> ExchangeTurn {
        let previous = self.previous_exchange.take();
        let other = previous.filter(|(import, id)| certified && *import == epoch && *id != lease).map(|(_, id)| id);
        if certified {
            self.previous_exchange = Some((epoch, lease));
        }
        ExchangeTurn { epoch, lease, other }
    }
}

/// A connection belonging to the preceding collector may wait one turn in
/// its existing seat. Only the current collector may use a response or dial.
pub(super) struct ExchangeTurn {
    epoch: u64,
    lease: Hash64,
    other: Option<Hash64>,
}

impl ExchangeTurn {
    pub(super) fn overlapping(&self) -> bool {
        self.other.is_some()
    }

    pub(super) fn current(&self, epoch: u64, lease: Hash64) -> bool {
        self.epoch == epoch && self.lease == lease
    }

    pub(super) fn retained(&self, epoch: u64, lease: Hash64) -> bool {
        self.current(epoch, lease) || (self.epoch == epoch && self.other == Some(lease))
    }
}

impl Request {
    fn allows(self, assignment: Hash64, intent: Option<&Attempt>) -> bool {
        match self {
            Self::Poll { fresh } => fresh || intent.is_some(),
            Self::Reply { assignment: wanted, fresh } => wanted == assignment && (fresh || intent.is_some()),
            Self::Collect => intent.is_some_and(|a| a.seat == 0),
        }
    }
}

/// A local deferral may let the other committee progress. Never skip
/// integrity failures or a change of the selected snapshot.
pub(super) fn first_eligible<T>(
    targets: Vec<Target>,
    mut inspect: impl FnMut(Target) -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    for target in targets {
        if let Some(candidate) = inspect(target)? {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn check_initial(terms: &Terms, role: CertifiedRole, distance: u16) -> io::Result<()> {
    if terms.version != CycleLeaseV1::CERTIFIED_SUCCESSOR
        || distance > terms.maximum_successor_generations
        || (distance == 0) != (role.assignment == terms.initial_assignment)
        || (distance == 0 && (role.authority != terms.initial_authority || role.certificate != terms.initial_source_anchor))
    {
        return Err(bad("certified cycle changes its signed source or successor bound"));
    }
    Ok(())
}

impl LeaseSource {
    pub(super) fn certified_targets(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        epoch: &CommonVssEpoch,
        blue: u64,
        daa: u64,
        request: Request,
    ) -> io::Result<Vec<Target>> {
        // Never infer the first certified edge from the initial bootstrap.
        let active = match (epoch.authority_id, epoch.authority_block()) {
            (Some(authority), Some(certificate)) if state.tb1_common_handover(epoch.round_ref(RecoveryPurpose::Role))?.is_some() => {
                Some(CertifiedRole { assignment: epoch.assignment, generation: epoch.epoch_number, authority, certificate })
            }
            _ => None,
        };
        // Only the next certified edge and the live assignment are eligible.
        // A committee that never activated cannot serve as a predecessor.
        let mut targets = Vec::with_capacity(2);
        for role in [certified::pending_at(params, state, blue, daa)?, active].into_iter().flatten() {
            let intent = self.attempts.iter().find(|a| a.lease.role_assignment == role.assignment);
            if !request.allows(role.assignment, intent)
                || !self.terms.allows(daa, intent.is_none())
                || (intent.is_none() && self.attempts.len() >= usize::from(self.terms.maximum_leases))
            {
                continue;
            }
            let mut seat = None;
            for i in 0..4 {
                let row = state.tb1_common_duty_keys(role.assignment, i)?.ok_or(io::ErrorKind::WouldBlock)?;
                if row.assignment != role.assignment || row.seat != i {
                    return Err(bad("certified cycle changed its seat binding"));
                }
                if key_id(&row.signing_key) == self.terms.worker && seat.replace(usize::from(i)).is_some() {
                    return Err(bad("worker occupies multiple certified seats"));
                }
            }
            let Some(seat) = seat else { continue };
            let Some(distance) = successor_generation(
                state,
                self.terms.initial_assignment,
                self.terms.initial_authority,
                role.assignment,
                self.terms.maximum_successor_generations,
            )?
            else {
                continue;
            };
            check_initial(&self.terms, role, distance)?;
            if self.already_selected(role.assignment, role.generation, role.certificate, seat, |id| {
                Ok(state.fast_cycle_lease(id)?.map(|row| row.lease))
            })? {
                continue;
            }
            targets.push((daa, role.certificate, role.assignment, role.generation, seat, Some(role.authority)));
        }
        Ok(targets)
    }

    // V4 admission at the candidate does not imply V4 at B. The incumbent
    // can predate the fence even while its successor is eligible. Only skip
    // a confirmed pre-fence origin with no durable reservation to reconcile.
    // At or after the fence the full native certificate checks still follow.
    pub(super) fn certificate_in_window(
        &self,
        target: Target,
        block: Hash64,
        daa: u64,
        activation: Option<u64>,
    ) -> io::Result<bool> {
        let (candidate, source, assignment, generation, _, authority) = target;
        let Some(cut) = activation.filter(|&at| at != u64::MAX && at <= candidate) else {
            return Err(bad("certified lease candidate lacks its activation"));
        };
        if self.terms.version != CycleLeaseV1::CERTIFIED_SUCCESSOR || authority.is_none()
            || block != source || source == Hash64::default() || daa > candidate
        {
            return Err(bad("certified lease history differs from the selected origin"));
        }
        if daa >= cut {
            return Ok(true);
        }
        if self.reserved_generation(assignment, generation).is_some() {
            return Err(bad("SigningStateUncertain: reserved generation has a pre-activation certificate"));
        }
        Ok(false)
    }

    // A completed exchange cannot advance on Poll and an incomplete
    // collector cannot submit. Do not let unavailable history for either
    // delay the other assignment. Never issue a draft from this hint.
    pub(super) fn eligible_draft<T>(
        &self, request: Request, target: Target, draft: impl FnOnce() -> io::Result<Option<(Attempt, T)>>,
    ) -> io::Result<Option<(Attempt, T)>> {
        let (_, anchor, assignment, generation, seat, authority) = target;
        if self.terms.version != CycleLeaseV1::CERTIFIED_SUCCESSOR {
            return draft();
        }
        if authority.is_none() {
            return Err(bad("certified lease target lacks its selected authority"));
        }
        let retained = self.attempts.iter().find(|a| {
            a.lease.role_assignment == assignment && a.lease.role_epoch == generation
                && a.lease.source_anchor == anchor && usize::from(a.seat) == seat
        });
        if let Some(saved) = retained {
            if !self.certified_intent_ready(request, saved)? {
                return Ok(None);
            }
        }
        let Some((attempt, context)) = draft()? else { return Ok(None) };
        if let Some(saved) = retained {
            if saved != &attempt {
                return Err(bad("SigningStateUncertain: certified lease changed after reservation"));
            }
        } else if !self.certified_intent_ready(request, &attempt)? {
            return Ok(None);
        }
        Ok(Some((attempt, context)))
    }

    pub(super) fn certified_intent_ready(&self, request: Request, attempt: &Attempt) -> io::Result<bool> {
        let intent = self.reserved_generation(attempt.lease.role_assignment, attempt.lease.role_epoch).map(|i| &self.attempts[i]);
        if intent.is_some_and(|saved| saved != attempt) {
            return Err(bad("SigningStateUncertain: certified lease changed after reservation"));
        }
        if !request.allows(attempt.lease.role_assignment, intent) {
            return Ok(false);
        }
        if matches!(request, Request::Poll { .. }) && intent.is_some() && attempt.seat != 0 {
            // Reply requests still reopen the original grant. A completed
            // follower must not monopolize local drafting for both roles.
            if self.peer_record(attempt.lease.id(), attempt.seat).present(&self.root)? {
                return Ok(false);
            }
        }
        if attempt.seat == 0 && intent.is_some() && !matches!(request, Request::Reply { .. }) {
            // Once all four records exist there is no exchange to initiate.
            // Submission still reopens all eight signatures. Neither a
            // missing record nor a completed collector can pin the other lane.
            let id = attempt.lease.id();
            for seat in 0..4 {
                if !self.peer_record(id, seat).present(&self.root)? {
                    return Ok(matches!(request, Request::Poll { .. }));
                }
            }
            return Ok(matches!(request, Request::Collect));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_certificate_is_explicit_and_later_edges_bounded() {
        use borsh::BorshDeserialize;
        let h = Hash64::from_u64_word;
        let mut policy = Terms::deserialize_reader(&mut std::io::repeat(0)).unwrap();
        policy.version = CycleLeaseV1::CERTIFIED_SUCCESSOR;
        policy.initial_assignment = h(1);
        policy.initial_authority = h(2);
        policy.initial_source_anchor = h(3);
        policy.maximum_successor_generations = 2;
        let first = CertifiedRole { assignment: h(1), authority: h(2), certificate: h(3), generation: 1 };
        assert!(check_initial(&policy, first, 0).is_ok());
        assert!(check_initial(&policy, CertifiedRole { certificate: h(4), ..first }, 0).is_err());
        assert!(check_initial(&policy, CertifiedRole { authority: h(4), ..first }, 0).is_err());
        assert!(check_initial(&policy, first, 1).is_err());
        let successor = CertifiedRole { assignment: h(4), authority: h(5), certificate: h(6), generation: 3 };
        assert!(check_initial(&policy, successor, 2).is_ok());
        assert!(check_initial(&policy, successor, 3).is_err());
        policy.version = CycleLeaseV1::RESIDENT;
        assert!(check_initial(&policy, first, 0).is_err());
    }
}
