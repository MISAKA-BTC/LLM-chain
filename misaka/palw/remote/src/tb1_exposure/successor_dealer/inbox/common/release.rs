//! Keep an exposed common ROLE journal under observation across selected-plan rollback and restart.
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
    let round = epoch.round_ref(RecoveryPurpose::Role);
    let key = epoch.keys.get(seat).ok_or_else(|| invalid("unknown common ROLE custody seat"))?;
    let id = binding(epoch.assignment, round, seat as u8, key);
    SuccessorExposureJournal::provision_bound(dir, id, seat as u32)?;
    let mut manifest = OpenOptions::new().create_new(true).write(true).mode(0o600).open(dir.join("role-journal"))?;
    manifest.write_all(&round.as_bytes())?;
    manifest.write_all(&[seat as u8])?;
    manifest.write_all(key)?;
    manifest.sync_all()?;
    File::open(dir)?.sync_all()
}

#[derive(Default)]
pub struct CommonRoleJournals(BTreeMap<Hash64, SuccessorExposureJournal>);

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
                let load = || -> io::Result<SuccessorExposureJournal> {
                    let mut bytes = Vec::new();
                    let manifest = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                        .open(dir.join("role-journal"))?;
                    if !manifest.metadata()?.is_file() {
                        return Err(invalid("invalid common ROLE journal manifest"));
                    }
                    manifest.take(2018).read_to_end(&mut bytes)?;
                    if bytes.len() != 2017 || bytes[64] >= 4 {
                        return Err(invalid("invalid common ROLE journal dimensions"));
                    }
                    let round = Hash64::from_bytes(bytes[..64].try_into().unwrap());
                    let key: [u8; 1952] = bytes[65..].try_into().unwrap();
                    let id = binding(assignment, round, bytes[64], &key);
                    SuccessorExposureJournal::resume_bound(&dir, id, MLDSA65VerificationKey::new(key), bytes[64] as u32)
                        .map(|(j, _)| j)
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
        for journal in self.0.values_mut() {
            result = result.and(journal.observe_branch(native));
        }
        result
    }

    pub fn release(
        &mut self,
        native: &dyn ConsensusApi,
        root: &Path,
        expected: Hash64,
        seat: usize,
        key: &MLDSA65KeyPair,
        storage: &[u8; 32],
    ) -> io::Result<Option<(Hash64, Hash64, Vec<u8>)>> {
        self.observe(native, root)?;
        let import_epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let Some(RoleSource::Common(epoch)) = native.palw_tb1_role_source(tip)? else { return Ok(None) };
        if epoch.assignment != expected || epoch.keys.get(seat).map(|k| k.as_slice()) != Some(key.verification_key.as_slice()) {
            return Err(invalid("common ROLE release key or assignment differs"));
        }
        let journal = self.0.get_mut(&expected).ok_or_else(|| invalid("missing persistent common ROLE journal"))?;
        let round = epoch.round_ref(RecoveryPurpose::Role);
        if journal.id != binding(expected, round, seat as u8, &epoch.keys[seat])
            || journal.slot as usize != seat
            || journal.key.as_slice() != key.verification_key.as_slice()
        {
            return Err(invalid("common ROLE journal binding differs"));
        }
        let schedule = &epoch.plan.rounds[RecoveryPurpose::Role.ordinal() as usize];
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if head.hash != tip || !(schedule.release_from_daa..schedule.deadline_exclusive_daa).contains(&head.daa_score) {
            return Ok(None);
        }
        let Some((selected, limit)) = native.palw_tb1_open_role_freeze(tip, round)? else { return Ok(None) };
        let close = selected.block;
        if selected.round != round
            || selected.terms.policy_root() != schedule.freeze_policy
            || !native.is_chain_ancestor_of(epoch.activated_at, selected.ready_cut).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(selected.ready_cut, close).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(close, head.pruning_point).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(close, native.finality_point()).map_err(io::Error::other)?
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
        let dir = directory(root, &epoch);
        let mut shares = Vec::new();
        for dealer in ready.qualified_dealers() {
            let end = ready.ends[dealer].ok_or_else(|| invalid("missing qualified common dealer transcript"))?;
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
