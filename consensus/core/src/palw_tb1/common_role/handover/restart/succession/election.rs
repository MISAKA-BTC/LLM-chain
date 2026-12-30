//! Freeze both lanes together before either can disclose a share.
mod stored;
pub use stored::StoredElection;

use super::{Calendar, Transition, Window, hash, populated, valid};
use crate::{
    Hash64,
    palw_tb1::{
        common_role::{intent::succession::Frozen, promotion::Roster},
        publication::{PublicationLimits, certificate_commitment},
        qualification::Tb1Qualification,
        releases::{Tb1BeaconCertificate, Tb1BeaconSeed, Tb1ReleaseCut, Tb1ReleaseSet, Tb1SignedRelease},
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Purpose {
    Ordinary,
    Independent,
    Return,
}

impl Purpose {
    pub fn domain(self) -> &'static [u8] {
        match self {
            Self::Ordinary => b"MISAKA/TB1/succession/ordinary/share/v1",
            Self::Independent => b"MISAKA/TB1/succession/independent/share/v1",
            Self::Return => b"MISAKA/TB1/succession/return/share/v1",
        }
    }
    pub fn round(self, transition: Transition, rules: Hash64, authority: Hash64) -> Hash64 {
        hash(b"MISAKA/TB1/succession/round/v1", &(transition, rules, authority, self))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Lane {
    pub candidates: Hash64,
    pub vss: Hash64,
    pub qualification: Hash64,
    pub release_from: u64,
    pub release_until: u64,
    pub registrations: Vec<Window>,
}
impl Lane {
    fn valid(&self, closed: u64, max: u32) -> bool {
        populated(&[self.candidates, self.vss, self.qualification])
            && closed < self.release_from
            && self.release_from < self.release_until
            && !self.registrations.is_empty()
            && self.registrations.len() <= max as usize
            && self.registrations.iter().copied().all(valid)
            && self.registrations.windows(2).all(|pair| pair[1].open.reached(pair[0].close))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Contract {
    pub transition: Transition,
    pub rules: Hash64,
    pub authority: Hash64,
    pub reservations: Hash64,
    pub holder_root: Hash64,
    pub calendar: Calendar,
    pub max_candidates: u32,
    pub closed: u64,
    pub ordinary: Lane,
    pub independent: Lane,
}

/// Rebuilt from selected evidence. No deserialization from a sender's claim.
pub struct Election {
    pub(super) contract: Hash64,
    pub(super) purpose: Purpose,
    pub(super) result: Hash64,
    pub(super) roster: Roster,
    pub(super) keys: Vec<Hash64>,
}

impl Election {
    pub fn roster(&self) -> &Roster {
        &self.roster
    }
    pub fn ranked_keys(&self) -> &[Hash64] {
        &self.keys
    }
    pub fn result(&self) -> Hash64 {
        self.result
    }
}

impl Contract {
    pub fn id(&self) -> Hash64 {
        hash(b"MISAKA/TB1/succession/paired-freeze/v1", self)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        let t = self.transition;
        let [a, b] = [&self.ordinary, &self.independent];
        if !populated(&[t.network, t.genesis, t.predecessor, self.rules, self.authority, self.reservations, self.holder_root])
            || t.generation == 0
            || !self.calendar.valid()
            || self.max_candidates < 4
            || !a.valid(self.closed, self.max_candidates)
            || !b.valid(self.closed, self.max_candidates)
            || a.vss == b.vss
            || a.qualification == b.qualification
            || a.candidates == b.candidates
            || b.registrations.iter().any(|w| !inside(w, &self.calendar.recovery_registration))
            || a.registrations.iter().any(|w| !self.calendar.same_successor.close.reached(w.close))
        {
            return Err("unbound or overlapping TB1 succession lanes");
        }
        Ok(())
    }

    pub fn freeze(&self, purpose: Purpose) -> Result<Hash64, &'static str> {
        self.validate()?;
        if purpose == Purpose::Return {
            return Err("return requires fresh VSS");
        }
        Ok(hash(b"MISAKA/TB1/succession/freeze/v1", &(self.id(), purpose)))
    }

    pub fn elect(&self, purpose: Purpose, proof: Publication<'_, '_>) -> Result<Election, &'static str> {
        Ok(self.verified(purpose, &proof)?.0)
    }

    pub fn elect_stored(&self, purpose: Purpose, proof: Publication<'_, '_>) -> Result<StoredElection, &'static str> {
        let (election, certificate) = self.verified(purpose, &proof)?;
        StoredElection::capture(election, &proof, &certificate)
    }

    fn verified<'a>(
        &self,
        purpose: Purpose,
        proof: &Publication<'a, '_>,
    ) -> Result<(Election, Tb1BeaconCertificate<'a, usize>), &'static str> {
        let freeze = self.freeze(purpose)?;
        let lane = match purpose {
            Purpose::Ordinary => &self.ordinary,
            Purpose::Independent => &self.independent,
            Purpose::Return => return Err("recursive election"),
        };
        proof.verify(self, purpose, self.authority, self.holder_root, self.closed, lane, freeze)
    }
}

pub(super) fn inside(inner: &Window, outer: &Window) -> bool {
    inner.open.reached(outer.open) && outer.close.reached(inner.close)
}
pub struct Publication<'a, 'r> {
    pub candidates: &'r Frozen,
    pub batch: Hash64,
    pub cut: Tb1ReleaseCut<'a>,
    pub qualification: &'r Tb1Qualification<'a>,
    pub rows: &'r BTreeMap<usize, Tb1SignedRelease<'a, 'r>>,
    pub limits: PublicationLimits,
}

impl<'a> Publication<'a, '_> {
    #[allow(clippy::too_many_arguments)]
    fn verify(
        &self,
        c: &Contract,
        purpose: Purpose,
        authority: Hash64,
        holders: Hash64,
        closed: u64,
        lane: &Lane,
        freeze: Hash64,
    ) -> Result<(Election, Tb1BeaconCertificate<'a, usize>), &'static str> {
        let round = purpose.round(c.transition, c.rules, authority);
        let q = self.qualification;
        if self.batch == Hash64::default()
            || self.candidates.root != lane.candidates
            || !self.candidates.matches(c.transition, c.rules, round, purpose == Purpose::Independent)
            || self.candidates.candidates.len() > c.max_candidates as usize
            || self.cut.context.round_ref != round.as_byte_slice()
            || self.cut.context.freeze_id != freeze.as_bytes()
            || self.cut.context.qual_root != lane.qualification.as_bytes()
            || self.cut.closed_at != closed
            || self.cut.release_from != lane.release_from
            || self.cut.deadline_exclusive != lane.release_until
            || q.roster.f != 1
            || q.roster.holder_keys.len() != 4
            || q.dealers.len() < 3
            || q.roster_root().ok() != Some(holders.as_bytes())
        {
            return Err("TB1 release differs from original freeze");
        }
        let (result, seed, cert) = authenticate(self.batch, &self.cut, q, self.rows, self.limits, purpose)?;
        let candidates = &self.candidates.candidates;
        let roster = Roster::draw(round, freeze, &seed, candidates, lane.registrations.clone())?;
        let keys = roster.ranked_keys(candidates, &self.candidates.keys)?;
        Ok((Election { contract: c.id(), purpose, result, roster, keys }, cert))
    }
}

/// Live acceptance and retained publications use the same signature domain,
/// dealer quorum, certificate reconstruction and seed derivation.
fn authenticate<'a>(
    batch: Hash64,
    cut: &Tb1ReleaseCut<'a>,
    q: &Tb1Qualification<'a>,
    rows: &BTreeMap<usize, Tb1SignedRelease<'a, '_>>,
    limits: PublicationLimits,
    purpose: Purpose,
) -> Result<(Hash64, Tb1BeaconSeed, Tb1BeaconCertificate<'a, usize>), &'static str> {
    if batch == Hash64::default() || crate::palw_tb1::check_qualified(q.roster.coordinates, q.roster.f, q.dealers).is_err() {
        return Err("inconsistent succession qualification");
    }
    let set = Tb1ReleaseSet::new_in_domain(cut, q, rows, limits.records, limits.message_bytes, purpose.domain())
        .map_err(|_| "invalid succession release")?;
    let cert = set.assemble(limits.matrix_cells).map_err(|_| "insufficient succession releases")?;
    let seed = set.verify_seed(&cert).map_err(|_| "invalid succession certificate")?;
    let result = Hash64::from_bytes(certificate_commitment(batch, &cert).map_err(|_| "invalid succession result")?);
    Ok((result, seed, cert))
}

/// The recovery members can commit to only one new ordinary round.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ReturnFreeze {
    pub lane: Lane,
    pub closed: u64,
    pub certify: Window,
    pub start: Window,
}

impl ReturnFreeze {
    pub fn plan(&self, c: &Contract, assignment: Hash64) -> Result<super::start::ReturnPlan, &'static str> {
        let term = c.calendar.recovery_term;
        let l = &self.lane;
        if !l.valid(self.closed, c.max_candidates)
            || !inside(&self.certify, &term)
            || !inside(&self.start, &term)
            || !valid(self.start)
            || !valid(self.certify)
            || !self.start.open.reached(self.certify.close)
            || l.registrations.iter().any(|w| !inside(w, &term) || !self.start.close.reached(w.close))
            || [&c.ordinary, &c.independent]
                .iter()
                .any(|old| old.vss == l.vss || old.qualification == l.qualification || old.candidates == l.candidates)
        {
            return Err("reused or expired return ROLE");
        }
        Ok(super::start::ReturnPlan {
            freeze: hash(b"MISAKA/TB1/succession/return-freeze/v1", &(c.id(), assignment, self)),
            certify: self.certify,
            start: self.start,
        })
    }

    pub fn elect(&self, c: &Contract, record: &super::start::Record, proof: Publication<'_, '_>) -> Result<Election, &'static str> {
        Ok(self.verified(c, record, &proof)?.0)
    }

    pub fn elect_stored(
        &self,
        c: &Contract,
        record: &super::start::Record,
        proof: Publication<'_, '_>,
    ) -> Result<StoredElection, &'static str> {
        let (election, certificate) = self.verified(c, record, &proof)?;
        StoredElection::capture(election, &proof, &certificate)
    }

    fn verified<'a>(
        &self,
        c: &Contract,
        record: &super::start::Record,
        proof: &Publication<'a, '_>,
    ) -> Result<(Election, Tb1BeaconCertificate<'a, usize>), &'static str> {
        c.validate()?;
        let super::start::State::Preparing(start, plan) = &record.state else { return Err("no pending recovery handover") };
        if start.assignment == Hash64::default()
            || record.contract != c.id()
            || record.key != c.transition.key()
            || *plan != self.plan(c, start.assignment)?
        {
            return Err("different recovery handover");
        }
        proof.verify(c, Purpose::Return, start.assignment, start.holder_root, self.closed, &self.lane, plan.freeze)
    }
}
