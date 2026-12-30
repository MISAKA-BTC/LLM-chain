//! Authenticated selected-state projection. Persist public releases only.
//! A serialized value cannot be used as a live Election without reopening it.
use super::*;
use crate::{
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_tb1::{
        Tb1Field,
        common_role::CommonRoleSeat,
        qualification::Tb1Roster,
        reconstruction::matrix_cells,
        release_batch_carrier::MAX_SUCCESSOR_PACKET_BYTES,
        releases::{Tb1HolderRelease, Tb1ReleaseContext},
    },
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Release {
    ordinal: u32,
    slot: u8,
    accepted: u64,
    shares: Vec<[u8; 66]>,
    signature: Vec<u8>,
}

/// Retain only the distinct rows cited by the accepted dealer certificates.
/// Keep the original ordinals even when an unrelated release was ignored.
fn references(cert: &Tb1BeaconCertificate<'_, usize>) -> BTreeSet<usize> {
    cert.dealers.iter().flat_map(|d| d.supporting_releases.iter().copied()).collect()
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct StoredElection {
    contract: Hash64,
    purpose: Purpose,
    result: Hash64,
    ranking: Hash64,
    ranked: Vec<CommonRoleSeat>,
    keys: Vec<Hash64>,
    batch: Hash64,
    holder_root: Hash64,
    holders: Vec<([u8; 66], [u8; MLDSA87_PUBKEY_LEN])>,
    dealers: Vec<u8>,
    preparation_deadline: u64,
    stable_at: u64,
    certificate_at: u64,
    releases: Vec<Release>,
}

impl StoredElection {
    pub(crate) fn certificate_at(&self) -> u64 {
        self.certificate_at
    }
    pub fn purpose(&self) -> Purpose {
        self.purpose
    }
    pub fn result(&self) -> Hash64 {
        self.result
    }
    pub fn batch(&self) -> Hash64 {
        self.batch
    }
    pub fn holder_root(&self) -> Hash64 {
        self.holder_root
    }

    pub(super) fn capture(
        election: Election,
        proof: &Publication<'_, '_>,
        certificate: &Tb1BeaconCertificate<'_, usize>,
    ) -> Result<Self, &'static str> {
        Self::retain(election, proof.batch, &proof.cut, proof.qualification, proof.rows, certificate)
    }

    fn retain(
        election: Election,
        batch: Hash64,
        cut: &Tb1ReleaseCut<'_>,
        q: &Tb1Qualification<'_>,
        rows: &BTreeMap<usize, Tb1SignedRelease<'_, '_>>,
        certificate: &Tb1BeaconCertificate<'_, usize>,
    ) -> Result<Self, &'static str> {
        let mut releases = Vec::with_capacity(4);
        for ordinal in references(certificate) {
            let signed = rows.get(&ordinal).ok_or("missing supporting ROLE release")?;
            releases.push(Release {
                ordinal: u32::try_from(ordinal).map_err(|_| "invalid ROLE release ordinal")?,
                slot: signed.row.holder_slot as u8,
                accepted: signed.accepted_position,
                shares: signed.row.shares.iter().map(|(_, y)| y.to_bytes()).collect(),
                signature: signed.signature.to_vec(),
            });
        }
        let mut holders = Vec::with_capacity(4);
        for (x, key) in q.roster.coordinates.iter().zip(q.roster.holder_keys) {
            holders.push((x.to_bytes(), key.as_slice().try_into().map_err(|_| "invalid ROLE release key")?));
        }
        Ok(Self {
            contract: election.contract,
            purpose: election.purpose,
            result: election.result,
            ranking: election.roster.commitment(&election.keys)?,
            ranked: election.roster.ranked,
            keys: election.keys,
            batch,
            holder_root: Hash64::from_bytes(q.roster_root().map_err(|_| "invalid ROLE release roster")?),
            holders,
            dealers: q.dealers.iter().map(|&slot| slot as u8).collect(),
            preparation_deadline: q.preparation_deadline,
            stable_at: cut.stable_at,
            certificate_at: cut.certificate_at,
            releases,
        })
    }

    /// The selected ledger authenticates this record and independently checks
    /// the consent root and key bindings. For a return the ledger must also
    /// match holder_root() against the recovery start for the given assignment.
    pub fn reopen(&self, c: &Contract, returning: Option<(&ReturnFreeze, Hash64)>) -> Result<Election, &'static str> {
        c.validate()?;
        if self.contract != c.id()
            || self.ranked.len() > c.max_candidates as usize
            || self.ranked.len() < 4
            || self.ranked.len() != self.keys.len()
        {
            return Err("different retained ROLE contract or candidate count");
        }
        let (lane, authority, closed, freeze) = match (self.purpose, returning) {
            (Purpose::Return, Some((returning, assignment))) if assignment != Hash64::default() => {
                (&returning.lane, assignment, returning.closed, returning.plan(c, assignment)?.freeze)
            }
            (Purpose::Ordinary | Purpose::Independent, None) if self.holder_root == c.holder_root => {
                let lane = if self.purpose == Purpose::Ordinary { &c.ordinary } else { &c.independent };
                (lane, c.authority, c.closed, c.freeze(self.purpose)?)
            }
            _ => return Err("different retained ROLE authority"),
        };
        let round = self.purpose.round(c.transition, c.rules, authority);
        let seed = self.verify_releases(lane, closed, round, freeze)?;
        let mut candidates = self.ranked.clone();
        candidates.sort_unstable_by_key(|s| s.operator);
        let roster = Roster::draw(round, freeze, &seed, &candidates, lane.registrations.clone())?;
        if roster.ranked != self.ranked || roster.commitment(&self.keys)? != self.ranking {
            return Err("retained ROLE ranking or keys changed");
        }
        Ok(Election { contract: self.contract, purpose: self.purpose, result: self.result, roster, keys: self.keys.clone() })
    }

    fn verify_releases(&self, lane: &Lane, closed: u64, round: Hash64, freeze: Hash64) -> Result<Tb1BeaconSeed, &'static str> {
        if self.holders.len() != 4
            || !(3..=4).contains(&self.dealers.len())
            || !(3..=4).contains(&self.releases.len())
            || !self.releases.windows(2).all(|r| r[0].ordinal < r[1].ordinal)
            || self
                .releases
                .iter()
                .any(|r| r.slot >= 4 || r.shares.len() != self.dealers.len() || r.signature.len() != MLDSA87_SIGNATURE_LEN)
        {
            return Err("invalid retained ROLE support");
        }
        let context = Tb1ReleaseContext {
            round_ref: round.as_byte_slice(),
            freeze_id: freeze.as_bytes(),
            qual_root: lane.qualification.as_bytes(),
        };
        let cut = Tb1ReleaseCut {
            context,
            closed_at: closed,
            stable_at: self.stable_at,
            release_from: lane.release_from,
            deadline_exclusive: lane.release_until,
            certificate_at: self.certificate_at,
        };
        let coordinates = self
            .holders
            .iter()
            .map(|(x, _)| Tb1Field::from_bytes(x))
            .collect::<Option<Vec<_>>>()
            .ok_or("invalid retained ROLE coordinate")?;
        let holder_keys: Vec<_> = self.holders.iter().map(|(_, key)| MLDSA87VerificationKey::new(*key)).collect();
        let dealers: Vec<_> = self.dealers.iter().map(|&n| usize::from(n)).collect();
        let q = Tb1Qualification {
            round_ref: context.round_ref,
            qual_root: context.qual_root,
            roster: Tb1Roster { coordinates: &coordinates, holder_keys: &holder_keys, f: 1 },
            preparation_deadline: self.preparation_deadline,
            dealers: &dealers,
        };
        if q.roster_root().ok() != Some(self.holder_root.as_bytes()) {
            return Err("retained ROLE holder keys differ from original roster");
        }
        let mut shares = Vec::with_capacity(4);
        for r in &self.releases {
            shares.push(
                dealers
                    .iter()
                    .zip(&r.shares)
                    .map(|(&dealer, y)| Tb1Field::from_bytes(y).map(|v| (dealer, v)))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("invalid retained ROLE share")?,
            );
        }
        let mut rows = BTreeMap::new();
        for (r, points) in self.releases.iter().zip(&shares) {
            rows.insert(
                r.ordinal as usize,
                Tb1SignedRelease {
                    row: Tb1HolderRelease { context, holder_slot: usize::from(r.slot), shares: points },
                    accepted_position: r.accepted,
                    signature: &r.signature,
                },
            );
        }
        // Fixed upper bounds for 4 holders, 4 dealers and one faulty holder.
        // The live path already enforced its own profile's carriage limits.
        let limits = PublicationLimits {
            records: 4,
            message_bytes: MAX_SUCCESSOR_PACKET_BYTES - MLDSA87_SIGNATURE_LEN,
            matrix_cells: 4 * matrix_cells(1, 1, 4).map_err(|_| "invalid retained ROLE limits")?,
        };
        let (result, seed, cert) = authenticate(self.batch, &cut, &q, &rows, limits, self.purpose)?;
        if result != self.result || !references(&cert).iter().eq(rows.keys()) {
            return Err("retained ROLE certificate or supporting references differ");
        }
        Ok(seed)
    }
}

#[cfg(test)]
mod tests;
