//! RFC-0006 §9.6. The ROLE contract commits to two disjoint start
//! windows for the same future work. Both transport the very same opening.
//! Neither window can change the selected roster, randomness, or service cuts.
use super::super::{authorization::Statement, digest};
use super::{Contingency, Intent, Review, review_contingency};
use crate::{Hash64, config::params::Params, palw_state_v2::PalwChainStateV2};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub(crate) const ROW: &[u8; 8] = b"TB1RST01";
pub(crate) const BYTES: usize = 5 * 64 + 6 * 8 + 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, BorshSerialize, BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartWindows {
    pub normal_until_offset: u64,
    pub from_offset: u64,
    pub until_offset: u64,
}

impl RestartWindows {
    pub fn valid(&self) -> bool {
        self.normal_until_offset > 0 && self.normal_until_offset <= self.from_offset && self.from_offset < self.until_offset
    }

    /// Included in the ROLE freeze signed by every successor key registration,
    /// and in the decision authenticated by the predecessor quorum.
    pub fn rules_id(&self, base: Hash64) -> Hash64 {
        digest(b"MISAKA/TB1/selected-generation/restart/v1", &borsh::to_vec(&(base, self)).expect("fixed restart policy"))
    }
}

pub fn consumption_key(statement: &Statement) -> Hash64 {
    let identity = (statement.genesis, statement.parent_assignment, statement.role_result, statement.generation);
    digest(b"MISAKA/TB1/selected-generation/start-once/v1", &borsh::to_vec(&identity).expect("fixed start identity"))
}

/// Fixed-size native row. The retained certificate contains the complete
/// signed plan and key commitments. The accepting blocks are local provenance,
/// never inputs to consumption_key.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Record {
    pub assignment: Hash64,
    pub authority: Hash64,
    pub certified_block: Hash64,
    pub calendar: Hash64,
    pub windows: RestartWindows,
    pub service_from: u64,
    pub certified_at: u64,
    pub voters: u8,
    pub consumed_block: Hash64,
    pub consumed_at: u64,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid or missing authenticated TB1 restart plan")
}

fn policy(params: &Params, state: &PalwChainStateV2, s: &Statement) -> io::Result<Option<(Hash64, RestartWindows, u64)>> {
    let Some(decision) = state.tb1_generation_decision(s.freeze)? else { return Ok(None) };
    let selected = params.palw_tb1_generation.filter(|r| r.id() == decision.rules);
    if !decision.restart_enabled() {
        // Earlier contracts may outlive a later Fence.
        if selected.is_some_and(|r| r.restart.is_some()) {
            return Err(invalid());
        }
        return Ok(None);
    }
    let rules = selected.ok_or_else(invalid)?;
    let windows = rules.restart.ok_or_else(invalid)?;
    let freeze = state.tb1_common_role_freeze(s.role_round)?.ok_or_else(invalid)?;
    if rules.genesis != s.genesis
        || params.genesis.hash != s.genesis
        || freeze.id() != s.freeze
        || decision.predecessor != s.parent_assignment
        || freeze.terms.next_schedule != decision.rules
        || !rules.fits(&freeze.terms)
        || decision.opening()?.commitment() != s.schedule
    {
        return Err(invalid());
    }
    Ok(Some((rules.calendar_id(), windows, freeze.terms.service_from_daa)))
}

impl Record {
    /// Called only after authenticating the three distinct predecessor votes,
    /// all four selected key bindings, custody, duty funding and capacity.
    pub(crate) fn authorize(
        params: &Params,
        state: &PalwChainStateV2,
        s: &Statement,
        block: Hash64,
        daa: u64,
        signers: [usize; 3],
    ) -> io::Result<Option<(Hash64, Self)>> {
        let Some((calendar, windows, service_from)) = policy(params, state, s)? else { return Ok(None) };
        let key = consumption_key(s);
        let record = Self {
            assignment: s.freeze,
            authority: s.id(),
            certified_block: block,
            calendar,
            windows,
            service_from,
            certified_at: daa,
            voters: signers.into_iter().fold(0, |bits, i| bits | (1 << i)),
            consumed_block: Hash64::default(),
            consumed_at: 0,
        };
        record.plan(s)?;
        if state.tb1_restart_record(key)?.is_some() {
            return Err(invalid());
        }
        Ok(Some((key, record)))
    }

    pub(crate) fn matches_decision(
        &self,
        s: &Statement,
        decision: &super::super::generation::Decision,
        selected: &crate::palw_tb1::common_role::CommonRoleAssignment,
    ) -> io::Result<bool> {
        let opening = decision.opening()?;
        Ok(decision.restart_enabled()
            && decision.predecessor == s.parent_assignment
            && decision.rules == self.windows.rules_id(self.calendar)
            && opening.commitment() == s.schedule
            && decision.result(selected)? == s.role_result
            && self
                .service_from
                .checked_add(self.windows.until_offset)
                .is_some_and(|end| opening.rounds.iter().all(|r| end <= r.release_from_daa)))
    }

    fn plan(&self, s: &Statement) -> io::Result<Contingency<Hash64>> {
        if self.assignment != s.freeze
            || self.authority != s.id()
            || !self.windows.valid()
            || self.voters.count_ones() != 3
            || self.service_from < s.deadline_exclusive_daa
        {
            return Err(invalid());
        }
        let absolute = |offset| self.service_from.checked_add(offset).ok_or_else(invalid);
        let plan = Contingency {
            commitment: self.authority,
            consumption_key: consumption_key(s),
            certified_at: self.certified_at,
            predecessor_deadline: s.deadline_exclusive_daa,
            normal_until: absolute(self.windows.normal_until_offset)?,
            from_daa: absolute(self.windows.from_offset)?,
            until_daa: absolute(self.windows.until_offset)?,
            predecessor_votes: self.voters,
            // Statement::selected and snapshot import each verify the four
            // owner-bound key records before this review.
            successor_consents: s
                .key_commitments
                .iter()
                .enumerate()
                .fold(0, |mask, (i, id)| mask | (u8::from(*id != Hash64::default()) << i)),
        };
        // Verify the complete receipt even when evaluating a normal start.
        if review_contingency(Some(plan), Some((plan.consumption_key, false)), Intent::Pinned(s.id()), plan.from_daa)
            != Review::CheckRemainingResources
        {
            return Err(invalid());
        }
        Ok(plan)
    }

    pub(crate) fn allows(&self, s: &Statement, daa: u64) -> io::Result<bool> {
        let plan = self.plan(s)?;
        if self.consumed_block != Hash64::default() || self.consumed_at != 0 {
            return Ok(false);
        }
        Ok((self.service_from..plan.normal_until).contains(&daa)
            || review_contingency(Some(plan), Some((plan.consumption_key, false)), Intent::Pinned(s.id()), daa)
                == Review::CheckRemainingResources)
    }

    pub(crate) fn consume(mut self, block: Hash64, daa: u64) -> io::Result<Self> {
        let offset = daa.checked_sub(self.service_from).ok_or_else(invalid)?;
        if self.consumed_block != Hash64::default()
            || self.consumed_at != 0
            || block == Hash64::default()
            || daa == 0
            || !self.windows.valid()
            || (offset >= self.windows.normal_until_offset && !(self.windows.from_offset..self.windows.until_offset).contains(&offset))
        {
            return Err(invalid());
        }
        self.consumed_block = block;
        self.consumed_at = daa;
        Ok(self)
    }
}

/// Opaque admission result carried into the same native transition as the
/// reservation and handover. No wire decoder can supply a legacy permit.
#[derive(Clone)]
pub struct Permit {
    pub(crate) row: Option<Box<(Hash64, Record, u64)>>,
}

impl Permit {
    pub fn requires_funding(&self) -> bool {
        self.row.is_some()
    }
}

/// Requires a selected statement, reconstructed by the caller. Unknown
/// schedules, lost rows or conflicting predecessor edges cannot fall back.
pub fn admission(params: &Params, state: &PalwChainStateV2, s: &Statement, daa: u64) -> io::Result<Option<Permit>> {
    let Some((calendar, windows, service_from)) = policy(params, state, s)? else {
        return Ok(Some(Permit { row: None }));
    };
    let key = consumption_key(s);
    let row = state.tb1_restart_record(key)?.ok_or_else(invalid)?;
    // Signature verification was performed on insertion and is repeated on
    // snapshot import. Never authorize a start from a detached authority id.
    let retained = state.tb1_cohort_certificate(s.freeze)?.ok_or_else(invalid)?;
    let packet = retained.strip_prefix(s.message().as_slice()).ok_or_else(invalid)?;
    if packet.len() != super::super::authorization::CERTIFICATE_BYTES
        || !packet.starts_with(super::super::authorization::TAG)
        || (row.calendar, row.windows, row.service_from) != (calendar, windows, service_from)
        || state.tb1_cohort_successor(s.parent_authority)? != Some([s.freeze, s.id(), row.certified_block])
        || state.tb1_cohort_authority(s.freeze)? != Some(s.id())
    {
        return Err(invalid());
    }
    Ok(row.allows(s, daa)?.then(|| Permit { row: Some(Box::new((key, row, daa))) }))
}

#[cfg(test)]
pub(crate) fn fixture_plan(
    d: &super::super::generation::Decision,
    a: &crate::palw_tb1::common_role::CommonRoleAssignment,
    terms: &crate::palw_tb1::common_role::CommonRoleTerms,
) -> (Hash64, crate::palw_tb1::rebootstrap::RecoveryPlan) {
    (d.result(a).unwrap(), super::super::generation::plan(d.opening().unwrap(), terms, &a.seats).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_policy_distinguishes_changed_windows_and_forbids_overlap() {
        let base = Hash64::from_u64_word(1);
        let w = RestartWindows { normal_until_offset: 3, from_offset: 4, until_offset: 9 };
        assert!(w.valid());
        assert_ne!(w.rules_id(base), base);
        assert_ne!(w.rules_id(base), RestartWindows { from_offset: 3, ..w }.rules_id(base));
        assert_ne!(w.rules_id(base), w.rules_id(Hash64::from_u64_word(2)));
        assert!(!RestartWindows { normal_until_offset: 0, ..w }.valid());
        assert!(!RestartWindows { from_offset: 2, ..w }.valid());
        assert!(!RestartWindows { from_offset: 9, ..w }.valid());
    }
}
