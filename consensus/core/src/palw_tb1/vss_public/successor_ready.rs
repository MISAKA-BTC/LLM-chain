//! Reconstruct all four dealers at the immutable Ready deadline, using only
//! accepted lifecycle records on its selected chain.
use super::*;
use crate::palw_tb1::rebootstrap::RecoveryPurpose;

use crate::palw_state_v2::PalwChainStateV2;
use crate::palw_tb1::{common_role::CommonRoleSeat, rebootstrap::RecoveryPlan};

/// Public keys from the selected, owner-authorized duties of the first v2 cohort.
pub struct CommonVssEpoch {
    pub epoch_number: u64,
    pub assignment: Hash64,
    pub capacity_policy: Option<Hash64>,
    pub plan: RecoveryPlan,
    pub keys: [[u8; 2592]; 4],
    pub activated_at: Hash64,
    pub channels: [[Hash64; 3]; 4],
    /// Selected inclusion of each owner-authorized channel key opening.
    pub key_blocks: [Hash64; 4],
    /// Accepted key-bound initial authorization or authenticated predecessor edge, checked on load.
    pub authority_id: Option<Hash64>,
    authority_block: Option<Hash64>,
    // In a direct first term the plan describes the original role and
    // retention. It cannot be consumed as a fixed paid EXEC/PANEL pair.
    direct_initial: bool,
    event_service: bool,
    paid_cuts: Option<[Hash64; 2]>,
}

impl CommonVssEpoch {
    /// Selected key certification, distinct from the later handover block.
    pub fn authority_block(&self) -> Option<Hash64> { self.authority_block }

    pub fn direct_initial(&self) -> bool { self.direct_initial }

    /// The fixed ROLE exchange remains necessary for succession. Paid
    /// purposes of a direct start belong only to independent cycle leases.
    pub fn permits_scheduled_purpose(&self, purpose: RecoveryPurpose) -> bool {
        !self.direct_initial || purpose == RecoveryPurpose::Role
    }

    /// The original assignment selects the publication gate across restarts and reorgs.
    pub fn requires_short_freeze(&self, params: &crate::config::params::Params) -> io::Result<bool> {
        let Some(original) = self.capacity_policy else { return Ok(false) };
        params
            .palw_tb1_stage_capacity_policy()
            .filter(|policy| policy.id() == original)
            .map(|policy| policy.short_freeze)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unrecognized original TB1 capacity policy"))
    }

    /// Re-evaluate the signed schedule at PREPARED and close. Existing assignments
    /// retain the acceptance rules selected by their original policy digest.
    pub fn check_paid_window(&self, params: &crate::config::params::Params, blue: u64, daa: u64) -> io::Result<()> {
        if self.direct_initial {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "direct service requires an independent paid cycle"));
        }
        let Some(policy) = params.palw_tb1_stage_capacity_policy() else { return Ok(()) };
        if !policy.original_window || Some(policy.id()) != self.capacity_policy {
            return Ok(());
        }
        let [exec, panel, _] = &self.plan.rounds;
        if daa >= exec.release_from_daa {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "EXEC close must precede release"));
        }
        if self.event_service {
            let original = exec.vss_and_freeze_blue[5].checked_add(8);
            if !policy.short_freeze || original.is_none_or(|n| n >= panel.vss_and_freeze_blue[5]) || daa >= exec.deadline_exclusive_daa
            {
                return Err(io::Error::other("event-linked EXEC cannot leave an Original before PANEL"));
            }
            return Ok(());
        }
        if policy.short_freeze {
            crate::palw_tb1::qualification::check_short_release_reachable(
                blue,
                daa,
                exec.release_from_daa,
                panel.vss_and_freeze_blue[5],
                params.mergeset_size_limit_history().upper_bound(),
            )?;
        }
        crate::palw_tb1::qualification::check_original_window(
            exec.vss_and_freeze_blue[5],
            daa,
            exec.release_from_daa,
            exec.deadline_exclusive_daa,
            panel.vss_and_freeze_blue[5],
            policy.short_freeze,
        )
    }

    pub fn from_state(state: &PalwChainStateV2) -> io::Result<Option<Self>> {
        if let Some(round) = state.tb1_current_common_handover()? {
            let receipt = state.tb1_common_handover(round)?.ok_or_else(|| io::Error::other("missing selected TB1 handover"))?;
            if receipt.round() != round {
                return Err(io::Error::other("selected TB1 handover round mismatch"));
            }
            let epoch =
                Self::load(state, receipt.epoch_number, receipt.assignment, receipt.plan.clone(), &receipt.seats, Some(&receipt), None)?;
            return epoch.map(Some).ok_or_else(|| io::Error::other("selected TB1 handover lost its bound custody"));
        }
        Self::initial(state)
    }

    pub fn for_role_round(state: &PalwChainStateV2, round: Hash64) -> io::Result<Option<Self>> {
        if let Some(receipt) = state.tb1_common_handover(round)? {
            if receipt.round() != round {
                return Err(io::Error::other("common handover index mismatch"));
            }
            return Self::load(state, receipt.epoch_number, receipt.assignment, receipt.plan.clone(), &receipt.seats, Some(&receipt), None);
        }
        Ok(Self::initial(state)?.filter(|e| e.round_ref(RecoveryPurpose::Role) == round))
    }

    fn initial(state: &PalwChainStateV2) -> io::Result<Option<Self>> {
        if let Some(start) = state.tb1_common_direct_start()? {
            // A selected start consumes the same generation-one right. A
            // missing key after that point is never an unstarted committee.
            let epoch = Self::load(state, 1, start.assignment, start.plan.clone(), &start.seats, None, Some(&start))?;
            return epoch.map(Some).ok_or_else(|| io::Error::other("missing direct TB1 duty or registration"));
        }
        let Some(receipt) = state.tb1_common_initial_recovery()? else { return Ok(None) };
        let assignment = receipt.terms.assignment();
        Self::load(state, receipt.terms.generation, assignment, receipt.terms.plan, &receipt.terms.seats, None, None)
    }

    fn load(
        state: &PalwChainStateV2,
        epoch_number: u64,
        assignment: Hash64,
        plan: RecoveryPlan,
        seats: &[CommonRoleSeat; 4],
        opening: Option<&crate::palw_tb1::common_role::handover::Handover>,
        direct: Option<&crate::palw_tb1::direct::StartReceipt>,
    ) -> io::Result<Option<Self>> {
        let Some(duty) = state.tb1_common_service_duty(assignment).map_err(io::Error::other)? else { return Ok(None) };
        let mut keys = [[0; 2592]; 4];
        let mut latest = None;
        let mut channels = [[Hash64::default(); 3]; 4];
        let mut key_blocks = [Hash64::default(); 4];
        let mut commitments = [Hash64::default(); 4];
        for (index, seat) in seats.iter().enumerate() {
            let Some(binding) = state.tb1_common_duty_keys(assignment, index as u8)? else { return Ok(None) };
            if binding.assignment != assignment
                || usize::from(binding.seat) != index
                || binding.operator != seat.operator
                || binding.bond != seat.bond
                || duty.seats[index] != (seat.operator, seat.bond)
            {
                return Err(io::Error::other("common TB1 operational key differs from selected duty"));
            }
            let (block, blue) = state
                .tb1_common_key_point(assignment, index as u8)?
                .ok_or_else(|| io::Error::other("missing common TB1 key acceptance point"))?;
            if let Some(start) = direct
                && (block == Hash64::default() || block == start.block || blue >= start.blue)
            {
                return Err(io::Error::other("direct TB1 key must precede the selected start"));
            }
            if latest.is_none_or(|(previous, _)| blue > previous) {
                latest = Some((blue, block));
            }
            key_blocks[index] = block;
            commitments[index] = binding.successor_key_commitment();
            keys[index] = binding.signing_key;
            channels[index] = binding.channels;
        }
        let (_, activated_at) = latest.ok_or_else(|| io::Error::other("empty common TB1 roster"))?;
        let reserved = state.tb1_stage_reservation(assignment)?;
        let capacity_policy = match &reserved {
            Some(row) if row.assignment == assignment => Some(row.policy),
            Some(_) => return Err(io::Error::other("common duty capacity reservation names another assignment")),
            None => None,
        };
        let authority_id = state.tb1_cohort_authority(assignment)?;
        let authority_block = if let Some(start) = direct {
            use crate::palw_tb1::publication::initial;
            initial::check_direct(state, start, &commitments, reserved.as_ref())?;
            if duty.service_until_exclusive != start.service_until_exclusive
                || duty.evidence_until_exclusive != start.evidence_until_exclusive
                || duty.exposure_sompi == 0 || duty.exposure_sompi != start.exposure_sompi
                || authority_id != Some(start.authority)
            {
                return Err(io::Error::other("direct TB1 duty differs from the selected start"));
            }
            Some(start.block)
        } else {
            authority_id.map(|id| Self::verify_authority(state, opening, assignment, capacity_policy, &commitments, id)).transpose()?
        };
        let event_service = state.tb1_event_service(assignment)?;
        let mut epoch = Self {
            direct_initial: direct.is_some(),
            paid_cuts: None,
            event_service,
            epoch_number,
            assignment,
            capacity_policy,
            plan,
            keys,
            channels,
            key_blocks,
            authority_id,
            authority_block,
            activated_at: direct.map_or_else(|| opening.map_or(activated_at, |h| h.block), |start| start.block),
        };
        if opening.is_some() && let Some(ready) = state.tb1_common_joint_ready(assignment)?
            && !ready.matches_common(&epoch) {
            if state.tb1_generation_decision(assignment)?.is_none() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "missing Joint generation"));
            }
            epoch.bind_paid_cuts(&ready)?;
            let pair = crate::palw_tb1::qualification::QualifiedExecPanel::from_common_ready(state,&epoch,&ready)?;
            if state.common_prepared_row(ready.block)? != Some([assignment, epoch.round_ref(RecoveryPurpose::Role), Hash64::from_bytes(pair.commitment())]) {
                return Err(io::Error::new(io::ErrorKind::InvalidData,"unbound retained edge Joint"));
            }
        }
        Ok(Some(epoch))
    }

    // VSS keys are bound to the acceptance child. Exposure, release and
    // handover journals keep their original assignment-wide identities.
    pub(in crate::palw_tb1) fn bind_paid_cuts(&mut self,ready:&JointReadyReceipt)->io::Result<()> {
        let rounds=ready.rounds.each_ref().map(|r|r.round);
        if self.direct_initial || self.paid_cuts.is_some() || rounds[0]==rounds[1] || rounds.iter().any(|id|
            *id==Hash64::default() || RecoveryPurpose::ORDERED.iter().any(|p|*id==self.round_ref(*p)))
            || !ready.matches_rounds(self.assignment,|p|rounds[p.ordinal() as usize]) {
            return Err(io::Error::new(io::ErrorKind::InvalidData,"invalid edge VSS bindings"));
        }
        self.paid_cuts=Some(rounds);
        Ok(())
    }

    /// Only a verified pair is restored from the selected PREPARED row.
    /// A planned VSS exchange alone cannot enable paid publication.
    pub fn has_selected_joint(&self) -> bool {
        self.paid_cuts.is_some()
    }

    pub fn paid_round(&self,purpose:RecoveryPurpose)->Hash64 {
        self.paid_cuts.and_then(|ids| ids.get(purpose.ordinal() as usize).copied()).unwrap_or_else(||self.round_ref(purpose))
    }

    fn verify_authority(
        state: &PalwChainStateV2,
        opening: Option<&crate::palw_tb1::common_role::handover::Handover>,
        assignment: Hash64,
        capacity_policy: Option<Hash64>,
        keys: &[Hash64; 4],
        id: Hash64,
    ) -> io::Result<Hash64> {
        use crate::palw_tb1::{
            common_rebootstrap::{KEY_BOUND_DOMAIN, approval_id},
            common_role::handover::authorization::Statement,
        };
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "TB1 cohort authorization differs from the selected role or keys");
        let Some(handover) = opening else {
            let initial = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
            if initial.terms.assignment() != assignment
                || state.tb1_initial_successor_keys(assignment)?.as_ref() != Some(keys)
                || approval_id(KEY_BOUND_DOMAIN, &borsh::to_vec(&(&initial.terms, keys))?) != id
            {
                return Err(invalid());
            }
            return Ok(initial.block);
        };
        // The native predecessor edge already authenticates the prefix of the lineage.
        // Rebuild just this edge; replay cost must not grow linearly with the chain of generations.
        let (genesis, first, number, end) = if let Some(start) = state.tb1_common_direct_start()? {
            if state.tb1_common_initial_recovery()?.is_some() || state.tb1_initial_recovery()?.is_some() {
                return Err(invalid());
            }
            (start.genesis, start.assignment, 1, start.plan.rounds[2].deadline_exclusive_daa)
        } else {
            let initial = state.tb1_common_initial_recovery()?.ok_or_else(invalid)?;
            (initial.terms.genesis, initial.terms.assignment(), initial.terms.generation, initial.terms.plan.rounds[2].deadline_exclusive_daa)
        };
        let (previous, generation, deadline) = if let Some(p) = state.tb1_common_handover(handover.source_round)? {
            (p.assignment, p.epoch_number, p.plan.rounds[2].deadline_exclusive_daa)
        } else {
            (first, number, end)
        };
        let statement = Statement::from_predecessor(
            genesis,
            capacity_policy.ok_or_else(invalid)?,
            state,
            &handover.opening,
            previous,
            generation,
            deadline,
        )?;
        let base = handover.plan.commitments().map_err(|_| invalid())?.0;
        let expected = state
            .tb1_unanimous_event_intent(assignment)?
            .map_or(base, |intent| crate::palw_tb1::split_contract::authorized_event_plan(base, intent));
        if statement.role_round != handover.source_round
            || statement.generation != handover.epoch_number
            || statement.freeze != assignment
            || statement.key_commitments != *keys
            || statement.id() != id
            || statement.plan != expected
        {
            return Err(invalid());
        }
        match state.tb1_cohort_successor(statement.parent_authority)? {
            Some([selected, cohort, block]) if selected == assignment && cohort == id => Ok(block),
            _ => Err(invalid()),
        }
    }

    /// Publication mode is fixed by the signed capacity policy of the original assignment.
    pub fn uses_authenticated_policy(&self, policy: Option<Hash64>) -> io::Result<bool> {
        let required = policy.is_some() && self.capacity_policy == policy;
        if required != self.authority_block.is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 capacity profile and cohort authorization disagree"));
        }
        Ok(required)
    }

    /// Check the native point containing the quorum authorization and every opening before consuming the cohort.
    pub fn authenticated_at(&self, native: &dyn ConsensusApi, point: Hash64) -> io::Result<bool> {
        self.authenticated_at_by(point, |origin, tip| native.is_chain_ancestor_of(origin, tip).map_err(io::Error::other))
    }

    pub(crate) fn authenticated_at_by(
        &self,
        point: Hash64,
        mut selected_ancestor: impl FnMut(Hash64, Hash64) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let Some(block) = self.authority_block else { return Ok(false) };
        for origin in self.key_blocks.iter().copied().chain([block, self.activated_at]) {
            if origin != point && !selected_ancestor(origin, point)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn round_ref(&self, purpose: RecoveryPurpose) -> Hash64 {
        common_round_ref(self.assignment, purpose)
    }
}

/// The native common-duty round identifier for an accepted assignment and purpose.
pub fn common_round_ref(assignment: Hash64, purpose: RecoveryPurpose) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/TB1/testnet12/common-duty-round/v2")
            .chain_update(assignment.as_bytes())
            .chain_update(purpose.ordinal().to_le_bytes())
            .finalize()
            .into(),
    )
}

pub fn resolve_common_ready_cut(
    native: &dyn ConsensusApi,
    tip: Hash64,
    cut: Hash64,
    purpose: RecoveryPurpose,
    max_span: u64,
    epoch: &CommonVssEpoch,
) -> io::Result<SuccessorReadyCut> {
    if !epoch.permits_scheduled_purpose(purpose) {
        return Err(io::Error::other("direct TB1 cannot use a fixed paid cut"));
    }
    read_epoch_cut(native, tip, cut, purpose, max_span, PublicRoster::Common(epoch))
}

pub struct SuccessorReadyCut {
    pub round: Hash64,
    pub cut: Hash64,
    pub ends: [Option<Tb1VssEnd>; 4],
    pub holders: [BTreeSet<usize>; 4],
}

impl SuccessorReadyCut {
    pub fn qualified_dealers(&self) -> impl Iterator<Item = usize> + '_ {
        self.holders.iter().enumerate().filter_map(|(slot, votes)| (votes.len() >= 3).then_some(slot))
    }
}

pub fn resolve_successor_ready_cut(
    native: &dyn ConsensusApi,
    tip: Hash64,
    cut: Hash64,
    purpose: RecoveryPurpose,
    max_span: u64,
) -> io::Result<SuccessorReadyCut> {
    let source = native
        .palw_tb1_role_source(tip)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing selected successor keys"))?;
    source.read_purpose_ready(native, tip, cut, purpose, max_span)
}

/// Resolve the independent ROLE Ready deadline from the selected tip. A
/// skipped deadline has no cut. A bounded operator query never substitutes
/// a later block or an EXEC/PANEL qualification for missing ROLE evidence.
pub fn selected_role_ready_cut(native: &dyn ConsensusApi, tip: Hash64, max_span: u64) -> io::Result<Option<SuccessorReadyCut>> {
    selected_purpose_ready_cut(native, tip, RecoveryPurpose::Role, max_span)
}

pub fn selected_purpose_ready_cut(
    native: &dyn ConsensusApi,
    tip: Hash64,
    purpose: RecoveryPurpose,
    max_span: u64,
) -> io::Result<Option<SuccessorReadyCut>> {
    let Some(source) = native.palw_tb1_role_source(tip)? else { return Ok(None) };
    let scores = source.plan().rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let mut hash = tip;
    let mut blue = native.get_header_blue_score(hash).map_err(io::Error::other)?;
    if blue < scores[4] {
        return Ok(None);
    }
    if blue.checked_sub(scores[0]).is_none_or(|span| span > max_span) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "TB1 Ready history exceeds query limit"));
    }
    while blue > scores[4] {
        let selected = native.get_selected_parent_hash(hash).map_err(io::Error::other)?;
        let prior = native.get_header_blue_score(selected).map_err(io::Error::other)?;
        if prior >= blue {
            return Err(io::Error::other("inconsistent selected TB1 history"));
        }
        hash = selected;
        blue = prior;
    }
    if blue != scores[4] {
        return Ok(None);
    }
    source.read_purpose_ready(native, tip, hash, purpose, max_span).map(Some)
}

pub fn read_ready_cut(
    native: &dyn ConsensusApi,
    tip: Hash64,
    cut: Hash64,
    purpose: RecoveryPurpose,
    max_span: u64,
    receipt: &crate::palw_tb1::rebootstrap::RecoveryReceipt,
) -> io::Result<SuccessorReadyCut> {
    read_epoch_cut(native, tip, cut, purpose, max_span, PublicRoster::Successor(receipt))
}

fn read_epoch_cut(
    native: &dyn ConsensusApi,
    tip: Hash64,
    cut: Hash64,
    purpose: RecoveryPurpose,
    max_span: u64,
    roster: PublicRoster<'_>,
) -> io::Result<SuccessorReadyCut> {
    let (plan, authority, round) = match roster {
        PublicRoster::Successor(receipt) => (&receipt.plan, receipt.block, receipt.round_ref(purpose)),
        PublicRoster::Common(epoch) => (&epoch.plan, epoch.activated_at, epoch.round_ref(purpose)),
        PublicRoster::Bootstrap(_) | PublicRoster::FastCycle(_) | PublicRoster::FastCycleRetained(_) => {
            return Err(io::Error::other("expected successor TB1 roster"));
        }
    };
    let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
    if !native.is_chain_ancestor_of(cut, tip).map_err(io::Error::other)? {
        return Err(invalid("Ready deadline is outside selected history"));
    }
    let scores = plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let mut hash = cut;
    let mut blue = native.get_header_blue_score(hash).map_err(io::Error::other)?;
    if blue != scores[4] || scores[4].checked_sub(scores[0]).is_none_or(|span| span > max_span) {
        return Err(invalid("expected bounded successor Ready deadline"));
    }
    let mut blocks = Vec::new();
    let mut cuts = [Hash64::default(); 4];
    loop {
        if let Ok(i) = scores[..4].binary_search(&blue) {
            cuts[i] = hash;
        }
        if blue == scores[0] {
            break;
        }
        blocks.try_reserve(1).map_err(io::Error::other)?;
        blocks.push((hash, blue));
        let selected = native.get_selected_parent_hash(hash).map_err(io::Error::other)?;
        let prior = native.get_header_blue_score(selected).map_err(io::Error::other)?;
        if prior >= blue || prior < scores[0] {
            return Err(invalid("missing selected successor exchange boundary"));
        }
        hash = selected;
        blue = prior;
    }
    if cuts.contains(&Hash64::default()) {
        return Err(invalid("missing selected successor VSS phase cut"));
    }
    if !native.is_chain_ancestor_of(authority, cuts[0]).map_err(io::Error::other)? {
        return Err(invalid("successor authorization does not precede the exchange cut"));
    }
    verify_phase_history(native, purpose, roster, round, cut, cuts, [scores[0], scores[1], scores[2], scores[3], scores[4]], blocks)
}

fn apply_public(
    transcripts: &mut [PublicTranscript; 4], roster: PublicRoster<'_>, round: Hash64, phase: usize, cut: Hash64, payload: &[u8],
) {
    for (dealer, transcript) in transcripts.iter_mut().enumerate() {
        if phase != 0 && !transcript.has_complaints() {
            continue;
        }
        if let Some(frame) = decode_frame(roster, payload, &round.as_bytes(), dealer, phase as u8, cut) {
            let _ = transcript.apply(phase as u8, dealer, roster, frame);
            break;
        }
    }
}

// Keep the signed transcripts and dealer/holder quorum check common.
// Only the derivation of the five observed phase boundaries differs.
fn verify_phase_history(
    native: &dyn ConsensusApi, purpose: RecoveryPurpose, roster: PublicRoster<'_>, round: Hash64, cut: Hash64,
    cuts: [Hash64; 4], scores: [u64; 5], blocks: Vec<(Hash64, u64)>,
) -> io::Result<SuccessorReadyCut> {
    let mut transcripts: [PublicTranscript; 4] = Default::default();
    let mut result = SuccessorReadyCut { round, cut, ends: [None; 4], holders: Default::default() };
    for (hash, blue) in blocks.into_iter().rev() {
        let transactions = native.get_tb1_ready_transactions(hash, blue).map_err(io::Error::other)?;
        let phase = scores[1..4].partition_point(|&end| end < blue);
        for tx in transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
            if phase == 3 {
                for (dealer, end) in result.ends.iter().enumerate() {
                    if let Some(end) = end
                        && let Some(row) = (match roster {
                            PublicRoster::Successor(receipt) => {
                                super::super::ready_carrier::verify_successor_ready(&tx.payload, receipt, purpose, dealer, *end, blue)
                            }
                            PublicRoster::Common(epoch) => super::super::ready_carrier::verify_common_ready_window(
                                &tx.payload,
                                round,
                                [scores[3], scores[4]],
                                dealer,
                                *end,
                                blue,
                                |slot| epoch.keys.get(slot),
                            ),
                            PublicRoster::Bootstrap(_) | PublicRoster::FastCycle(_) | PublicRoster::FastCycleRetained(_) => None,
                        })
                    {
                        result.holders[dealer].insert(row.holder_slot);
                        break;
                    }
                }
            } else {
                apply_public(&mut transcripts, roster, round, phase, cuts[phase], &tx.payload);
            }
        }
        if blue == scores[3] {
            for (dealer, transcript) in transcripts.iter().enumerate() {
                result.ends[dealer] = transcript.passed(3).then(|| Tb1VssEnd {
                    end_anchor: cuts[3].as_bytes(),
                    transcript_root: transcript.root(&round.as_bytes(), dealer, &cuts),
                });
            }
        }
    }
    Ok(result)
}

/// Read only. Never produces a legacy Joint receipt or uses the historical
/// round domain. Verify every selected edge back to the recorded exchange.
pub(crate) fn review_edge_ready(
    native: &dyn ConsensusApi, epoch: &CommonVssEpoch, purpose: RecoveryPurpose, round: Hash64,
    phases: [crate::palw_tb1::common_role::handover::generation::selected_edges::Header; 5], span: u64,
) -> io::Result<SuccessorReadyCut> {
    let blocks = edge_history(native, epoch, purpose, round, &phases, span)?;
    let [start, complaint, reveal, consistent, ready] = phases.map(|h| Hash64::from_bytes(h.block));
    verify_phase_history(native, purpose, PublicRoster::Common(epoch), round, ready,
        [start, complaint, reveal, consistent], phases.map(|h| h.blue), blocks)
}

// Use the same selected-parent and original authorization checks when
// signing a partial phase as when reconstructing the complete Ready set.
fn edge_history(
    native: &dyn ConsensusApi, epoch: &CommonVssEpoch, purpose: RecoveryPurpose, round: Hash64,
    phases: &[crate::palw_tb1::common_role::handover::generation::selected_edges::Header], span: u64,
) -> io::Result<Vec<(Hash64, u64)>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "inconsistent selected-edge Ready history");
    if phases.is_empty() || phases.len() > 5 || span > 1_000_000 || span < (phases.len() - 1) as u64 || phases.windows(2).any(|p| p[0].blue >= p[1].blue || p[0].daa > p[1].daa)
        || round == epoch.round_ref(purpose) || round == Hash64::default() {
        return Err(invalid());
    }
    let start = Hash64::from_bytes(phases[0].block);
    if !epoch.authenticated_at(native, start)? { return Err(invalid()); }
    let mut blocks = Vec::new();
    let mut current = Hash64::from_bytes(phases[phases.len()-1].block);
    let mut next = phases.len();
    let mut newer: Option<(u64, u64)> = None;
    for edge in 0..=span {
        let header = native.get_header(current).map_err(io::Error::other)?;
        let parent = native.get_selected_parent_hash(current).map_err(io::Error::other)?;
        if header.hash != current || crate::hashing::header::hash(&header) != current || !header.direct_parents().contains(&parent)
            || newer.is_some_and(|(blue, daa)| blue <= header.blue_score || daa < header.daa_score) {
            return Err(invalid());
        }
        let expected = phases[next.checked_sub(1).ok_or_else(invalid)?];
        if header.blue_score <= expected.blue {
            if (current.as_bytes(), parent.as_bytes(), header.blue_score, header.daa_score)
                != (expected.block, expected.parent, expected.blue, expected.daa) { return Err(invalid()); }
            next -= 1;
        }
        if edge == span {
            if next != 0 || current != start { return Err(invalid()); }
            break;
        }
        blocks.try_reserve(1).map_err(io::Error::other)?;
        blocks.push((current, header.blue_score));
        newer = Some((header.blue_score, header.daa_score));
        current = parent;
    }
    Ok(blocks)
}

pub mod edge_public;

/// One-time recording of the public qualification evidence, before EXEC freeze.
/// Funding and resource availability are separate checks at the point of use.
pub const COMMON_JOINT_TAG: &[u8; 8] = b"TB1JRD02";
pub const JOINT_READY_TAG: &[u8; 8] = b"TB1JRD01";

#[derive(Clone, serde::Serialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedReadyCut {
    pub round: Hash64,
    pub cut: Hash64,
    // Each present row is (transcript root, end anchor) in dealer order.
    pub ends: [Option<(Hash64, Hash64)>; 4],
    pub holder_masks: [u8; 4],
}

impl RetainedReadyCut {
    /// Every qualified column in roster order, including dealers for which a
    /// particular holder missed the public Ready window.
    pub fn qualified_ends(&self) -> impl Iterator<Item = (usize, Tb1VssEnd)> + '_ {
        self.ends.iter().zip(self.holder_masks).enumerate().filter_map(|(dealer, (end, mask))| {
            let (root, anchor) = (*end)?;
            (mask.count_ones() >= 3).then_some((dealer, Tb1VssEnd { transcript_root: root.as_bytes(), end_anchor: anchor.as_bytes() }))
        })
    }
}

#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct JointReadyReceipt {
    pub block: Hash64,
    pub parent: Hash64,
    pub plan: Hash64,
    pub rounds: [RetainedReadyCut; 2],
}

impl JointReadyReceipt {
    pub fn matches_recovery(&self, recovery: &crate::palw_tb1::rebootstrap::RecoveryReceipt) -> bool {
        self.matches_rounds(recovery.statement.successor, |p| recovery.round_ref(p))
    }

    pub fn matches_common(&self, epoch: &CommonVssEpoch) -> bool {
        !epoch.direct_initial && self.matches_rounds(epoch.assignment, |p| epoch.paid_round(p))
    }

    fn matches_rounds(&self, plan: Hash64, round: impl Fn(RecoveryPurpose) -> Hash64) -> bool {
        self.plan == plan
            && self.rounds.iter().zip([RecoveryPurpose::Exec, RecoveryPurpose::Panel]).all(|(cut, purpose)| {
                cut.round == round(purpose)
                    && cut.cut != Hash64::default()
                    && cut.ends.iter().zip(cut.holder_masks).all(|(end, mask)| mask < 16 && (mask == 0 || end.is_some()))
                    && cut.holder_masks.iter().filter(|mask| mask.count_ones() >= 3).count() >= 3
            })
    }
}

/// Recompute a retained dealer output for a holder that still has its
/// authenticated private inputs. Only the exact qualified public end can open it.
#[allow(clippy::too_many_arguments)]
pub fn restore_ready_share(
    native: &dyn ConsensusApi,
    recovery: &crate::palw_tb1::rebootstrap::RecoveryReceipt,
    purpose: RecoveryPurpose,
    dealer: usize,
    holder: usize,
    end: Tb1VssEnd,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
) -> io::Result<Tb1Field> {
    let scores = recovery.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let anchor = Hash64::from_bytes(end.end_anchor);
    let (cut, outcome) = ready_share_at_cut(
        native,
        anchor,
        recovery,
        purpose,
        dealer,
        holder,
        row,
        column,
        incoming,
        scores[3].checked_sub(scores[0]).ok_or_else(|| io::Error::other("invalid VSS interval"))?,
    )?;
    match outcome {
        Some((replayed, value)) if cut == anchor && replayed == end => Ok(value),
        _ => Err(io::Error::other("private VSS replay differs from joint Ready")),
    }
}

use crate::palw_native_resource_v1::wire::wire_struct;
wire_struct!(RetainedReadyCut; Hash64, Hash64, [Option<(Hash64, Hash64)>; 4], [u8; 4]);
wire_struct!(JointReadyReceipt; Hash64, Hash64, Hash64, [RetainedReadyCut; 2]);

/// Locate both signed deadlines from the known selected parent. The carrier
/// cannot supply a competing branch, a subset of dealers, or a Ready cutoff.
pub fn joint_ready_at_parent(
    native: &dyn ConsensusApi,
    recovery: &crate::palw_tb1::rebootstrap::RecoveryReceipt,
    parent: Hash64,
    candidate: &crate::block::Block,
) -> io::Result<Option<JointReadyReceipt>> {
    joint_epoch_ready(
        native,
        &recovery.plan,
        recovery.statement.successor,
        PublicRoster::Successor(recovery),
        parent,
        &candidate.header,
    )
}

pub fn common_joint_ready_at_parent(
    native: &dyn ConsensusApi,
    epoch: &CommonVssEpoch,
    parent: Hash64,
    candidate: &crate::block::Block,
) -> io::Result<Option<JointReadyReceipt>> {
    common_joint_ready_for_header(native, epoch, parent, &candidate.header)
}

/// Template and acceptance reconstruct the same pair of cuts. The prospective
/// block hash identifies the receipt after inclusion and is outside the marker.
pub fn common_joint_ready_for_header(
    native: &dyn ConsensusApi,
    epoch: &CommonVssEpoch,
    parent: Hash64,
    header: &crate::header::Header,
) -> io::Result<Option<JointReadyReceipt>> {
    if epoch.direct_initial {
        // Normal lease preparation and Ready are in fast_vss.
        return Ok(None);
    }
    joint_epoch_ready(native, &epoch.plan, epoch.assignment, PublicRoster::Common(epoch), parent, header)
}

fn joint_epoch_ready(
    native: &dyn ConsensusApi,
    plan: &RecoveryPlan,
    plan_id: Hash64,
    roster: PublicRoster<'_>,
    parent: Hash64,
    candidate: &crate::header::Header,
) -> io::Result<Option<JointReadyReceipt>> {
    let [exec, panel, _] = &plan.rounds;
    let deadlines = [exec.vss_and_freeze_blue[4], panel.vss_and_freeze_blue[4]];
    if candidate.blue_score <= deadlines[0].max(deadlines[1])
        || candidate.blue_score >= exec.vss_and_freeze_blue[5]
        || candidate.daa_score >= exec.release_from_daa
    {
        return Ok(None);
    }
    let mut hash = parent;
    let mut blue = native.get_header_blue_score(hash).map_err(io::Error::other)?;
    let mut cuts = [None; 2];
    loop {
        for (index, deadline) in deadlines.iter().enumerate() {
            if blue == *deadline {
                cuts[index] = Some(hash);
            }
        }
        if blue <= deadlines[0].min(deadlines[1]) {
            break;
        }
        let selected = native.get_selected_parent_hash(hash).map_err(io::Error::other)?;
        let prior = native.get_header_blue_score(selected).map_err(io::Error::other)?;
        if prior >= blue {
            return Err(io::Error::other("inconsistent selected Ready history"));
        }
        hash = selected;
        blue = prior;
    }
    let [Some(exec_cut), Some(panel_cut)] = cuts else { return Ok(None) };
    let resolve = |purpose: RecoveryPurpose, cut| -> io::Result<Option<RetainedReadyCut>> {
        let scores = plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
        let evidence = read_epoch_cut(native, parent, cut, purpose, scores[4] - scores[0], roster)?;
        if evidence.qualified_dealers().count() < 3 {
            return Ok(None);
        }
        Ok(Some(RetainedReadyCut {
            round: evidence.round,
            cut,
            ends: evidence.ends.map(|end| end.map(|e| (Hash64::from_bytes(e.transcript_root), Hash64::from_bytes(e.end_anchor)))),
            holder_masks: evidence.holders.map(|holders| holders.iter().fold(0u8, |mask, slot| mask | (1u8 << *slot))),
        }))
    };
    let Some(exec) = resolve(RecoveryPurpose::Exec, exec_cut)? else { return Ok(None) };
    let Some(panel) = resolve(RecoveryPurpose::Panel, panel_cut)? else { return Ok(None) };
    Ok(Some(JointReadyReceipt { block: candidate.hash, parent, plan: plan_id, rounds: [exec, panel] }))
}

#[cfg(test)]
mod common_ready_tests {
    use super::*;
    use crate::palw_tb1::{
        qualification::Tb1Ready,
        ready_carrier::{COMMON_READY_CONTEXT, common_ready_message, verify_common_ready},
    };
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn fast_release_depends_on_profile_and_selected_key_origins() {
        use crate::{
            errors::consensus::ConsensusResult,
            palw_tb1::{rebootstrap::RecoveryRound, short_freeze::ShortFreeze},
        };
        let h = Hash64::from_u64_word;
        struct History {
            selected: Vec<Hash64>,
        }
        impl ConsensusApi for History {
            fn is_chain_ancestor_of(&self, low: Hash64, high: Hash64) -> ConsensusResult<bool> {
                let pos = |id| self.selected.iter().position(|&x| x == id);
                Ok(pos(low).zip(pos(high)).is_some_and(|(a, b)| a <= b))
            }
        }
        let branch = History { selected: (1..=10).map(h).collect() };
        let policy = h(80);
        let mut epoch = CommonVssEpoch {
            direct_initial: false,
            event_service: false,
            paid_cuts: None,
            epoch_number: 2,
            assignment: h(90),
            capacity_policy: Some(policy),
            plan: RecoveryPlan {
                roster: h(32),
                suite: h(33),
                rounds: std::array::from_fn(|_| RecoveryRound {
                    vss_and_freeze_blue: [1, 2, 3, 4, 5, 6],
                    release_from_daa: 7,
                    deadline_exclusive_daa: 12,
                    freeze_policy: h(35),
                }),
            },
            keys: [[0; 2592]; 4],
            channels: [[h(41); 3]; 4],
            key_blocks: [h(3), h(4), h(5), h(6)],
            activated_at: h(8),
            authority_id: Some(h(11)),
            authority_block: Some(h(7)),
        };
        let freeze = ShortFreeze {
            network: h(12),
            ruleset: policy,
            assignment: epoch.assignment,
            purpose: RecoveryPurpose::Exec,
            round: epoch.round_ref(RecoveryPurpose::Exec),
            close: h(9),
            freeze_id: h(56),
        };
        assert!(freeze.cohort_is_stable(&branch, &epoch, h(2), Some(policy)).unwrap());
        assert!(freeze.cohort_is_stable(&branch, &epoch, h(9), None).is_err());
        epoch.key_blocks[0] = h(20);
        assert!(!freeze.cohort_is_stable(&branch, &epoch, h(2), Some(policy)).unwrap());
        epoch.key_blocks[0] = h(3);
        epoch.authority_block = Some(h(10));
        assert!(!freeze.cohort_is_stable(&branch, &epoch, h(2), Some(policy)).unwrap());
        epoch.authority_block = None;
        assert!(freeze.cohort_is_stable(&branch, &epoch, h(9), Some(policy)).is_err());
        assert!(!freeze.cohort_is_stable(&branch, &epoch, h(2), None).unwrap());
        assert!(freeze.cohort_is_stable(&branch, &epoch, h(9), None).unwrap());

        // Stable registrations and an accepted direct start certify a
        // roster, never a fixed paid pair from the retained ROLE plan.
        epoch.epoch_number = 1;
        epoch.authority_block = Some(epoch.activated_at);
        epoch.direct_initial = true;
        assert!(epoch.permits_scheduled_purpose(RecoveryPurpose::Role));
        assert!(epoch.check_paid_window(&crate::config::params::DEVNET_PARAMS, 6, 5).is_err());
        for purpose in [RecoveryPurpose::Exec, RecoveryPurpose::Panel] {
            assert!(resolve_common_ready_cut(&branch, h(10), h(9), purpose, 8, &epoch).is_err());
        }
    }

    fn signed_common_ready(row: &Tb1Ready<'_>, key: &ml_dsa_87::MLDSA87SigningKey) -> Vec<u8> {
        let mut packet = common_ready_message(row).unwrap();
        let signature = ml_dsa_87::sign(key, &packet, COMMON_READY_CONTEXT, [0; 32]).unwrap();
        packet.extend_from_slice(signature.as_slice());
        packet
    }

    /// Manual measurement on each target CPU with the same optimized test binary.
    #[test]
    #[ignore = "manual TB1 capacity measurement"]
    fn measure_common_ready87_verification() {
        use std::{hint::black_box, time::Instant};
        let round = common_round_ref(Hash64::from_bytes([11; 64]), RecoveryPurpose::Exec);
        let round_bytes = round.as_bytes();
        let end = Tb1VssEnd { end_anchor: [4; 64], transcript_root: [7; 64] };
        let cases: Vec<_> = (0u8..4)
            .map(|slot| {
                let key = ml_dsa_87::generate_key_pair([22 + slot; 32]);
                let public: [u8; 2592] = key.verification_key.as_slice().try_into().unwrap();
                let row = Tb1Ready {
                    round_ref: &round_bytes,
                    dealer_slot: 2,
                    holder_slot: usize::from(slot),
                    end,
                    position: 15,
                    signature: &[],
                };
                (public, signed_common_ready(&row, &key.signing_key))
            })
            .collect();
        let verify = |public: &[u8; 2592], packet: &[u8], holder| {
            verify_common_ready(packet, round, [1, 5, 10, 14, 20, 25], 2, end, 15, |slot| (slot == holder).then_some(public)).is_some()
        };
        for (slot, (key, packet)) in cases.iter().enumerate() {
            assert!(verify(key, packet, slot));
            assert!(!verify(&cases[(slot + 1) % cases.len()].0, packet, slot));
        }
        for sample in 0..5 {
            let start = Instant::now();
            for _ in 0..16 {
                for (slot, (key, packet)) in cases.iter().enumerate() {
                    assert!(verify(black_box(key), black_box(packet), slot));
                }
            }
            let elapsed = start.elapsed();
            println!(
                "common_ready87 sample={sample} verifications=64 elapsed_ns={} debug_assertions={}",
                elapsed.as_nanos(),
                cfg!(debug_assertions)
            );
        }
    }

    #[test]
    fn ready_binds_selected_key_round_end_and_original_window() {
        let assignment = Hash64::from_bytes([11; 64]);
        let round = common_round_ref(assignment, RecoveryPurpose::Role);
        let key = ml_dsa_87::generate_key_pair([22; 32]);
        let wrong = ml_dsa_87::generate_key_pair([23; 32]);
        let end = Tb1VssEnd { end_anchor: [4; 64], transcript_root: [7; 64] };
        let round_bytes = round.as_bytes();
        let row = Tb1Ready { round_ref: &round_bytes, dealer_slot: 2, holder_slot: 1, end, position: 15, signature: &[] };
        let message = signed_common_ready(&row, &key.signing_key);
        let check = |selected, packet_round, position, expected_end| {
            verify_common_ready(&message, packet_round, [1, 5, 10, 14, 20, 25], 2, expected_end, position, |slot| {
                (slot == 1).then_some(selected)
            })
            .is_some()
        };
        let selected = key.verification_key.as_slice().try_into().unwrap();
        let legacy = libcrux_ml_dsa::ml_dsa_65::generate_key_pair([22; 32]);
        let mut old = crate::palw_tb1::ready_carrier::successor_ready_message(&row).unwrap();
        let signature = libcrux_ml_dsa::ml_dsa_65::sign(
            &legacy.signing_key,
            &old,
            crate::palw_tb1::ready_carrier::SUCCESSOR_READY_CONTEXT,
            [0; 32],
        )
        .unwrap();
        old.extend_from_slice(signature.as_slice());
        let scores = [1, 5, 10, 14, 20, 25];
        assert!(verify_common_ready(&old, round, scores, 2, end, 15, |_| Some(selected)).is_none());
        let legacy_key = legacy.verification_key.as_slice().try_into().unwrap();
        let verify_old = |payload: &[u8]| {
            crate::palw_tb1::ready_carrier::verify_operational_ready(payload, round, scores, 2, end, 15, |_| Some(legacy_key))
                .is_some()
        };
        assert!(verify_old(&old));
        assert!(!verify_old(&message));
        assert!(check(selected, round, 15, end));
        assert!(check(selected, round, 20, end));
        assert!(!check(selected, round, 14, end));
        assert!(!check(selected, round, 21, end));
        assert!(!check(wrong.verification_key.as_slice().try_into().unwrap(), round, 15, end));
        assert!(!check(selected, common_round_ref(assignment, RecoveryPurpose::Panel), 15, end));
        assert!(!check(selected, common_round_ref(Hash64::from_bytes([12; 64]), RecoveryPurpose::Role), 15, end));
        assert!(!check(selected, round, 15, Tb1VssEnd { transcript_root: [8; 64], ..end }));
    }

    #[test]
    fn selected_ready_checks_only_the_observed_window_and_its_own_round() {
        use crate::palw_tb1::ready_carrier::verify_common_ready_window;
        let key = ml_dsa_87::generate_key_pair([39; 32]);
        let selected = key.verification_key.as_slice().try_into().unwrap();
        let round = Hash64::from_bytes([91; 64]);
        let old = common_round_ref(Hash64::from_bytes([11; 64]), RecoveryPurpose::Exec);
        let end = Tb1VssEnd { end_anchor: [8; 64], transcript_root: [9; 64] };
        let row = Tb1Ready { round_ref: round.as_byte_slice(), dealer_slot: 1, holder_slot: 2, end, position: 305, signature: &[] };
        let message = signed_common_ready(&row, &key.signing_key);
        let check = |id, position| {
            verify_common_ready_window(&message, id, [300, 317], 1, end, position, |slot| (slot == 2).then_some(selected)).is_some()
        };
        assert!(!check(round, 300));
        assert!(check(round, 305));
        assert!(check(round, 317));
        assert!(!check(round, 318));
        assert!(!check(old, 305));
    }
}
