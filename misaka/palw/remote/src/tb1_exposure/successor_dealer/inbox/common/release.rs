//! Keep exposed common duty journals under observation across selected-plan rollback and restart.
use super::*;
use crate::tb1_exposure::{SuccessorExposureJournal, Tb1HolderFreeze, stable_import_epoch};
use kaspa_consensus_core::palw_tb1::{
    common_role::{RoleSource, qualification_root},
    releases::{Tb1HolderRelease, Tb1ReleaseContext},
    signatures,
    vss_public::successor_ready::resolve_common_ready_cut,
};
use sha3::{Digest, Sha3_512};
use std::collections::BTreeMap;

fn binding(assignment: Hash64, round: Hash64, seat: u8, key: &[u8; 1952]) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(b"MISAKA/TB1/common-duty/role-exposure/v2")
        .chain_update(assignment.as_bytes())
        .chain_update(round.as_bytes())
        .chain_update([seat])
        .chain_update(key)
        .finalize()
        .into()
}

pub(super) fn provision(dir: &Path, epoch: &CommonVssEpoch, seat: usize) -> io::Result<()> {
    let key = epoch.keys.get(seat).ok_or_else(|| invalid("unknown common custody seat"))?;
    let mut manifest = OpenOptions::new().create_new(true).write(true).mode(0o600).open(dir.join("role-journal"))?;
    for purpose in RecoveryPurpose::ORDERED {
        let round = epoch.round_ref(purpose);
        let id = binding(epoch.assignment, round, seat as u8, key);
        SuccessorExposureJournal::provision_bound(dir, id, seat as u32)?;
        manifest.write_all(&round.as_bytes())?;
    }
    manifest.write_all(&[seat as u8])?;
    manifest.write_all(key)?;
    manifest.sync_all()?;
    File::open(dir)?.sync_all()
}

#[derive(Default)]
pub struct CommonRoleJournals(BTreeMap<Hash64, Vec<(Hash64, SuccessorExposureJournal)>>);

impl CommonRoleJournals {
    /// Discover durable assignment markers even when the assignment has left native state.
    pub fn observe(&mut self, native: &dyn ConsensusApi, root: &Path) -> io::Result<()> {
        let mut result = Ok(());
        for file in std::fs::read_dir(root)? {
            let path = file?.path();
            if path.extension() != Some(std::ffi::OsStr::new("provisioned")) {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|v| v.to_str()).and_then(|n| n.strip_prefix("common-tb1-")) else { continue };
            let assignment = name.parse::<Hash64>().map_err(|_| invalid("invalid common custody marker"))?;
            if let std::collections::btree_map::Entry::Vacant(row) = self.0.entry(assignment) {
                let dir = path.with_extension("");
                let load = || -> io::Result<Vec<(Hash64, SuccessorExposureJournal)>> {
                    let mut bytes = Vec::new();
                    let manifest = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                        .open(dir.join("role-journal"))?;
                    if !manifest.metadata()?.is_file() {
                        return Err(invalid("invalid common journal manifest"));
                    }
                    manifest.take(2146).read_to_end(&mut bytes)?;
                    // Previous installations provisioned only the ROLE round. No journal is manufactured on resume.
                    if !matches!(bytes.len(), 2017 | 2145) {
                        return Err(invalid("invalid common duty journal dimensions"));
                    }
                    let (rounds, seat_and_key) = bytes.split_at(bytes.len() - 1953);
                    let seat = seat_and_key[0];
                    if seat >= 4 {
                        return Err(invalid("invalid common duty journal seat"));
                    }
                    let key: [u8; 1952] = seat_and_key[1..].try_into().map_err(|_| invalid("invalid common duty key"))?;
                    let mut journals = Vec::new();
                    for r in rounds.chunks_exact(64) {
                        let round = Hash64::from_bytes(r.try_into().unwrap());
                        if journals.iter().any(|(v, _)| v == &round) {
                            return Err(invalid("repeated common duty journal"));
                        }
                        let id = binding(assignment, round, seat, &key);
                        let (journal, _) =
                            SuccessorExposureJournal::resume_bound(&dir, id, MLDSA65VerificationKey::new(key), seat as u32)?;
                        journals.push((round, journal));
                    }
                    Ok(journals)
                };
                match load() {
                    Ok(j) => {
                        row.insert(j);
                    }
                    Err(error) => {
                        result = result.and(Err(error));
                    }
                }
            }
        }
        for (_, journal) in self.0.values_mut().flatten() {
            result = result.and(journal.observe_branch(native));
        }
        result
    }

    /// Process at most one durable cohort per worker tick. Legacy single-ROLE
    /// manifests carry no mining journal and never become mining authority.
    pub fn next_mining_cohort(&self, after: Option<Hash64>) -> Option<(Hash64, usize, [Hash64; 2])> {
        use std::ops::Bound::{Excluded, Unbounded};
        let bounds = (after.map_or(Unbounded, Excluded), Unbounded);
        let (id, journals) = self.0.range(bounds).chain(self.0.iter()).find(|(_, journals)| journals.len() == 3)?;
        Some((*id, journals[0].1.slot as usize, [journals[0].0, journals[1].0]))
    }

    pub fn release(
        &mut self,
        native: &dyn ConsensusApi,
        root: &Path,
        expected: Hash64,
        purpose: RecoveryPurpose,
        close: Hash64,
        seat: usize,
        key: &MLDSA65KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<Option<(Hash64, Hash64, Vec<u8>)>> {
        self.observe(native, root)?;
        let import_epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let (epoch, mining_joint) = if matches!(purpose, RecoveryPurpose::Role) {
            let Some(RoleSource::Common(epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(None) };
            (epoch, None)
        } else {
            let Some((epoch, joint)) = native.palw_tb1_funded_mining_duty(tip, expected, seat, close, purpose)? else { return Ok(None) };
            (epoch, Some(joint))
        };
        if epoch.assignment != expected || epoch.keys.get(seat).map(|k| k.as_slice()) != Some(key.verification_key.as_slice()) {
            return Err(invalid("common ROLE release key or assignment differs"));
        }
        let round = epoch.round_ref(purpose);
        let journal = self
            .0
            .get_mut(&expected)
            .and_then(|js| js.iter_mut().find(|(r, _)| *r == round))
            .map(|(_, j)| j)
            .ok_or_else(|| invalid("missing persistent journal for the selected common duty"))?;
        if journal.id != binding(expected, round, seat as u8, &epoch.keys[seat])
            || journal.slot as usize != seat
            || journal.key.as_slice() != key.verification_key.as_slice()
        {
            return Err(invalid("common ROLE journal binding differs"));
        }
        let schedule = &epoch.plan.rounds[purpose.ordinal() as usize];
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if head.hash != tip || !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&head.daa_score) {
            return Ok(None);
        }
        if !native.is_chain_ancestor_of(close, head.pruning_point).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(close, native.finality_point()).map_err(io::Error::other)?
        {
            return Ok(None);
        }
        let (freeze, ends, limit) = if matches!(purpose, RecoveryPurpose::Role) {
            let Some((selected, limit)) = native.palw_tb1_open_role_freeze(tip, round)? else { return Ok(None) };
            if selected.block != close {
                return Err(invalid("different common ROLE close"));
            }
            if selected.round != round
                || selected.terms.policy_root() != schedule.freeze_policy
                || !native.is_chain_ancestor_of(epoch.activated_at, selected.ready_cut).map_err(io::Error::other)?
                || !native.is_chain_ancestor_of(selected.ready_cut, close).map_err(io::Error::other)?
            {
                return Ok(None);
            }
            let scores = schedule.vss_and_freeze_blue;
            let span = scores[4].checked_sub(scores[0]).ok_or_else(|| invalid("invalid ROLE Ready range"))?;
            let ready = resolve_common_ready_cut(native, tip, selected.ready_cut, RecoveryPurpose::Role, span, &epoch)?;
            let mask = ready.qualified_dealers().fold(0u8, |m, d| m | (1 << d));
            if ready.round != round
                || mask != selected.qualified_dealer_mask
                || qualification_root(&ready).map_err(invalid)? != selected.qual_root
            {
                return Err(invalid("qualified common dealers differ from ROLE freeze"));
            }
            let freeze = Tb1HolderFreeze {
                accepting_block: close,
                qual_root: selected.qual_root.as_bytes(),
                freeze_id: selected.id().as_bytes(),
                release_from_daa: schedule.release_from_daa,
                deadline_exclusive_daa: schedule.deadline_exclusive_daa,
            };
            let ends = ready
                .qualified_dealers()
                .map(|d| ready.ends[d].map(|end| (d, end)).ok_or_else(|| invalid("missing qualified ROLE end")))
                .collect::<io::Result<Vec<_>>>()?;
            (freeze, ends, limit)
        } else {
            use kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose;
            let mining = if matches!(purpose, RecoveryPurpose::Exec) { Tb1MiningPurpose::Exec } else { Tb1MiningPurpose::Panel };
            let selected = native.palw_tb1_holder_freeze(tip, close, mining)?;
            let joint = mining_joint.ok_or_else(|| invalid("missing original common joint Ready"))?;
            let r = selected.prepared.round();
            let cut = &joint.rounds[purpose.ordinal() as usize];
            if selected.close != close
                || !joint.matches_common(&epoch)
                || r.purpose != mining
                || r.schedule_id != expected.as_bytes()
                || r.logical_round != purpose.ordinal()
                || r.role_epoch != epoch.epoch_number
                || r.roster_root != epoch.plan.roster.as_bytes()
                || r.close_blue_score != schedule.vss_and_freeze_blue[5]
                || r.release_from_daa != schedule.release_from_daa
                || r.deadline_exclusive_daa != schedule.deadline_exclusive_daa
                || cut.round != round
                || !native.is_chain_ancestor_of(joint.block, close).map_err(io::Error::other)?
                || !cut.qualified_ends().map(|(d, _)| d).eq(selected.prepared.dealers().iter().copied())
            {
                return Err(invalid("common mining freeze differs from selected schedule or qualification"));
            }
            (Tb1HolderFreeze::from_selected(native, close, &selected)?, cut.qualified_ends().collect(), selected.message_limit)
        };
        let dir = directory(root, &epoch);
        let mut shares = Vec::new();
        for (dealer, end) in ends {
            let mut label = b"ready".to_vec();
            label.extend(end.end_anchor);
            label.extend(end.transcript_root);
            let [value] = entry(&dir, round, &label, dealer, seat, seat).read::<1>(storage)?;
            shares.push((dealer, value));
        }
        let context = Tb1ReleaseContext { round_ref: round.as_byte_slice(), qual_root: freeze.qual_root, freeze_id: freeze.freeze_id };
        let body = signatures::release_message(&Tb1HolderRelease { context, holder_slot: seat, shares: &shares }, limit)
            .ok_or_else(|| invalid("oversized common ROLE release"))?;
        let packet = super::super::reserve_and_sign(native, tip, import_epoch, freeze, body, key, journal)?;
        Ok(Some((round, close, packet)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_journal_is_scoped_to_original_assignment_round_seat_and_operational_key() {
        let a = Hash64::from_bytes([1; 64]);
        let b = Hash64::from_bytes([2; 64]);
        let k = [3; 1952];
        let id = binding(a, b, 1, &k);
        assert_ne!(id, binding(b, b, 1, &k));
        assert_ne!(id, binding(a, a, 1, &k));
        assert_ne!(id, binding(a, b, 2, &k));
        assert_ne!(id, binding(a, b, 1, &[4; 1952]));
    }
}
