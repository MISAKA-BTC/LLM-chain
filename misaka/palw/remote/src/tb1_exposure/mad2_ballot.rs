//! Isolated RFC-0067 ballot evidence. The assigned profile authenticates the
//! enrollment from selected-parent state. Legacy profiles use local enrollment.
mod publication;
pub use publication::{
    PublishedAdmissionVote, read_assigned_qf1_work_vote, read_exec_registration_vote, read_latest_qf1_work_vote,
    read_native_qf1_work_vote, read_published_qf1_work_vote,
};

use super::{invalid, stable_import_epoch};
use kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration;
use kaspa_consensus_core::{Hash64, api::ConsensusApi, palw_attempt_v2::palw_network_domain_v2_for};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87KeyPair, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub use kaspa_consensus_core::palw_tb1::mad2_quorum::SIGN_DOMAIN;
use kaspa_consensus_core::palw_tb1::mad2_admission::{self, AdmissionProposal};

pub struct AdmissionRoster<'a> {
    pub chain_id: &'a str,
    pub genesis: Hash64,
    pub epoch: u64,
    pub keys: &'a [MLDSA87VerificationKey],
    pub fault_budget: u32,
}

impl AdmissionRoster<'_> {
    fn network(&self) -> [u8; 64] {
        palw_network_domain_v2_for(self.chain_id.as_bytes(), Some(self.genesis)).as_bytes()
    }

    pub fn commitment(&self, limit: usize) -> io::Result<[u8; 64]> {
        let f = self.fault_budget as usize;
        if f == 0 || self.keys.len() > limit || f.checked_mul(3).and_then(|n| n.checked_add(1)) != Some(self.keys.len()) {
            return Err(invalid("invalid MAD2 admission roster size"));
        }
        let mut seen = BTreeSet::new();
        for key in self.keys {
            if !seen.insert(key.as_slice()) {
                return Err(invalid("duplicate MAD2 admission key"));
            }
        }
        Ok(kaspa_consensus_core::palw_tb1::mad2_authority::roster_marker(
            self.network(),
            self.epoch,
            self.fault_budget,
            self.keys.iter().map(|k| k.as_slice()),
        ))
    }
}

pub use kaspa_consensus_core::palw_tb1::mad2_proposal::{ModelClass, Proposal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Vote {
    No = 0,
    Yes = 1,
}

pub struct AdmissionSignature<'a> {
    pub slot: u32,
    pub signature: &'a MLDSA87Signature,
}

pub struct AdmissionEnrollment {
    pub accepting_block: Hash64,
    pub authorized_marker: [u8; 64],
    pub max_roster: usize,
}

pub struct OpenProposal<'a> {
    roster: &'a AdmissionRoster<'a>,
    anchor: Hash64,
    proposal: [u8; 64],
    vote_key: [u8; 64],
    deadline: u64,
    ballot_ledger: bool,
    common: bool,
    registered: Option<(&'a ReadoutRegistration, &'a [u8], Hash64)>,
}

impl<'a> OpenProposal<'a> {
    /// Open only an assigned, retained RFC-0007 ballot in the selected ledger.
    pub fn read_common(native: &dyn ConsensusApi, roster: &'a AdmissionRoster<'a>, enrollment: &AdmissionEnrollment, proposal: &AdmissionProposal, anchor: Hash64) -> io::Result<Self> {
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let authority = kaspa_consensus_core::palw_tb1::mad2_authority::AdmissionAuthorityReceipt {
            block: enrollment.accepting_block, marker: enrollment.authorized_marker, policy: proposal.policy, version: proposal.policy_version,
        };
        if authority.marker != roster.commitment(enrollment.max_roster)? { return Err(invalid("wrong opening roster")); }
        // The pending marker authenticates this exact receipt at the opening,
        // even when signing continues after a committee handover.
        let marker = proposal.commitment(authority);
        if native.palw_mad2_pending_marker(tip, roster.network(), anchor)? != Some(marker) {
            return Err(invalid("no matching pending common proposal"));
        }
        if native.get_sink() != tip || stable_import_epoch(native)? != epoch { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(Self::common(roster, authority, proposal, anchor))
    }

    fn common(roster: &'a AdmissionRoster<'a>, authority: kaspa_consensus_core::palw_tb1::mad2_authority::AdmissionAuthorityReceipt,
        proposal: &AdmissionProposal, anchor: Hash64) -> Self {
        let marker = proposal.commitment(authority);
        // Replacing a proposal or anchor on a fork cannot create another signing slot.
        let vote_key = proposal.vote_key(authority);
        Self { roster, anchor, proposal: marker, vote_key, deadline: proposal.deadline_exclusive, ballot_ledger: true, common: true, registered: None }
    }

    /// Read the same pending proposal from a node-verified carriage pinned by its child header.
    pub fn read_common_carriage(roster: &'a AdmissionRoster<'a>, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        anchor: Hash64) -> io::Result<Self> {
        let point = state.last_point().ok_or_else(|| invalid("empty common admission carriage"))?;
        let authority = state.frozen_admission_authority(anchor).or_else(|| state.mad2_admission_authority())
            .ok_or_else(|| invalid("missing admission authority"))?;
        let proposal = state.common_admission_pending(anchor, point.daa_score).ok_or_else(|| invalid("missing active common proposal"))?;
        if authority.marker != roster.commitment(roster.keys.len())? || authority.policy != proposal.policy || authority.version != proposal.policy_version {
            return Err(invalid("common carriage differs from assigned authority"));
        }
        Ok(Self::common(roster, authority, &proposal, anchor))
    }

    pub fn proposal_commitment(&self) -> Hash64 {
        Hash64::from_bytes(self.proposal)
    }

    /// Sign only after re-opening this proposal on the supplied pinned state. Share
    /// the immutable per-authority, model and generation journal with the online signer.
    pub fn sign_common_carriage(&self, state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, directory: &std::path::Path,
        slot: u32, key: &MLDSA87KeyPair, decision: Vote, randomness: [u8; 32]) -> io::Result<MLDSA87Signature> {
        let open = Self::read_common_carriage(self.roster, state, self.anchor)?;
        if !self.common || self.proposal != open.proposal || self.vote_key != open.vote_key
            || self.roster.keys.get(slot as usize).map(|k|k.as_slice()) != Some(key.verification_key.as_slice()) {
            return Err(invalid("different common proposal or assigned signer"));
        }
        sign_reserved(directory, self.vote_key, slot, key, self.ballot(decision), self.sign_domain(), randomness)
    }

    fn sign_domain(&self) -> &'static [u8] {
        if self.common { mad2_admission::SIGN_DOMAIN } else { SIGN_DOMAIN }
    }

    /// The enrollment block, assigned digest and bound come from the local
    /// authority configuration, independently of the proposal or its carrier.
    pub fn read(
        native: &dyn ConsensusApi,
        roster: &'a AdmissionRoster<'a>,
        enrollment: &AdmissionEnrollment,
        proposal: &Proposal,
        anchor: Hash64,
    ) -> io::Result<Self> {
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let digest = roster.commitment(enrollment.max_roster)?;
        let before = enrollment.accepting_block;
        let marker = proposal.commitment(before, digest);
        let assigned = match native.palw_mad2_admission_authority(tip).map_err(io::Error::other)? {
            Some(row) => {
                row.block == before && row.marker == digest && row.policy == proposal.policy && row.version == proposal.policy_version
            }
            None => native.palw_coinbase_commits_to(roster.network(), before, &digest).map_err(io::Error::other)?,
        };
        if !assigned || digest != enrollment.authorized_marker || before == anchor {
            return Err(invalid("MAD2 proposal outside its assigned authority"));
        }
        let (ballot_ledger, retained) = match native.palw_mad2_pending_marker(tip, roster.network(), anchor) {
            Ok(marker) => (true, marker),
            Err(e) if e.kind() == io::ErrorKind::Unsupported => (false, None),
            Err(e) => return Err(e),
        };
        // Historical ballot verification may reopen an already decided proposal.
        let valid = match retained {
            Some(value) => value == marker,
            None => {
                native.is_chain_ancestor_of(before, anchor).map_err(io::Error::other)?
                    && native.is_chain_ancestor_of(anchor, tip).map_err(io::Error::other)?
                    && native.palw_coinbase_commits_to(roster.network(), anchor, &marker).map_err(io::Error::other)?
                    && native.get_header(anchor).map_err(io::Error::other)?.daa_score < proposal.deadline_exclusive
            }
        };
        if !valid {
            return Err(invalid("MAD2 proposal outside its assigned authority or window"));
        }
        if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // A reorg can replace the opening anchor or the proposal contents.
        // Neither replacement creates a second signing slot for this generation.
        let vote_key = Sha3_512::new()
            .chain_update(b"MISAKA/private/MAD2/vote-key/v1")
            .chain_update(digest)
            .chain_update(proposal.id.as_bytes())
            .chain_update(proposal.generation.to_be_bytes())
            .finalize()
            .into();
        Ok(Self { roster, anchor, proposal: marker, vote_key, deadline: proposal.deadline_exclusive, ballot_ledger, common: false, registered: None })
    }

    /// Open an additional-model ballot only for the exact registered QF1
    /// instance. Revalidate on every signing and quorum use as the tip moves.
    pub fn read_registered_qf1(
        native: &dyn ConsensusApi,
        roster: &'a AdmissionRoster<'a>,
        enrollment: &AdmissionEnrollment,
        proposal: &Proposal,
        anchor: Hash64,
        model: &'a ReadoutRegistration,
        disclosure: &'a [u8],
    ) -> io::Result<Self> {
        if !matches!((proposal.requested, proposal.origin), (ModelClass::Additional, ModelClass::Additional))
            || model.descriptor != proposal.descriptor
        {
            return Err(invalid("MAD2 proposal differs from the additional QF1 descriptor"));
        }
        let tip = native.get_sink();
        let epoch = stable_import_epoch(native)?;
        let mut opened = Self::read(native, roster, enrollment, proposal, anchor)?;
        opened.registered = Some((model, disclosure, proposal.kernel_contract));
        opened.check_registered(native, tip)?;
        if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(opened)
    }

    fn check_registered(&self, native: &dyn ConsensusApi, parent: Hash64) -> io::Result<()> {
        if let Some((model, disclosure, expected)) = self.registered {
            let actual = native.palw_additional_qf1_kernel_contract(parent, model, disclosure).map_err(io::Error::other)?;
            if expected != actual {
                return Err(invalid("MAD2 kernel contract differs from selected registration"));
            }
        }
        Ok(())
    }

    pub fn ballot(&self, decision: Vote) -> [u8; 64] {
        if self.common { return mad2_admission::ballot(self.proposal, self.anchor, decision == Vote::Yes); }
        kaspa_consensus_core::palw_tb1::mad2_quorum::ballot(self.proposal, self.anchor, decision as u8)
    }

    /// Reserve the exact ballot outside chain undo before returning its signature.
    /// The signer must retain the same durable directory across process restarts.
    /// Loss or rollback of that directory destroys the local anti-equivocation guarantee.
    pub fn sign_vote(
        &self,
        native: &dyn ConsensusApi,
        directory: &std::path::Path,
        slot: u32,
        key: &MLDSA87KeyPair,
        decision: Vote,
        randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        if self.roster.keys.get(slot as usize).map(|k| k.as_slice()) != Some(key.verification_key.as_slice())
            || native.get_header(tip).map_err(io::Error::other)?.daa_score >= self.deadline
        {
            return Err(invalid("MAD2 signing slot or proposal is not current"));
        }
        let pending = match native.palw_mad2_pending_marker(tip, self.roster.network(), self.anchor) {
            Ok(marker) => marker == Some(self.proposal),
            Err(e) if e.kind() == io::ErrorKind::Unsupported && !self.ballot_ledger => {
                native.is_chain_ancestor_of(self.anchor, tip).map_err(io::Error::other)?
                    && native.palw_coinbase_commits_to(self.roster.network(), self.anchor, &self.proposal).map_err(io::Error::other)?
            }
            Err(e) => return Err(e),
        };
        if !pending {
            return Err(invalid("MAD2 proposal is no longer open at selected parent"));
        }
        self.check_registered(native, tip)?;
        let ballot = self.ballot(decision);
        let sig = sign_reserved(directory, self.vote_key, slot, key, ballot, self.sign_domain(), randomness)?;
        if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(sig)
    }

    pub fn quorum_marker(&self, vote: Vote, rows: &[AdmissionSignature<'_>]) -> io::Result<[u8; 64]> {
        let quorum_domain = if self.common { mad2_admission::QUORUM_DOMAIN } else {
            kaspa_consensus_core::palw_tb1::mad2_quorum::QUORUM_DOMAIN
        };
        kaspa_consensus_core::palw_tb1::mad2_quorum::verify_ordered_signatures(
            self.roster.keys.len(),
            |slot| self.roster.keys.get(slot)?.as_slice().try_into().ok(),
            rows.iter().map(|row| (row.slot, &row.signature.as_slice()[..])),
            self.ballot(vote), self.sign_domain(), quorum_domain,
        ).ok_or_else(|| invalid("invalid MAD2 quorum or signer rows"))
    }

    /// Match an included admission vote to the exact registered instance of a
    /// verified FOW1 work disclosure at its selected parent.
    pub fn read_qf1_work_quorum(
        &self,
        native: &dyn ConsensusApi,
        work: &kaspa_consensus_core::palw_tb1::qf1_work_carrier::CertifiedQf1Work<'_>,
        accepted: Hash64,
        vote: Vote,
        rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vote> {
        let (parent, model, disclosure) = work.registered_readout();
        let Some((target, wire, _)) = self.registered else {
            return Err(invalid("MAD2 work requires a checked QF1 proposal"));
        };
        if target.class != model.class
            || target.artifact != model.artifact
            || target.tokenizer != model.tokenizer
            || target.descriptor != model.descriptor
            || disclosure != wire
        {
            return Err(invalid("MAD2 proposal differs from the verified QF1 work registration"));
        }
        self.read_quorum(native, parent, accepted, vote, rows)
    }

    /// Read an included vote outcome at the caller's selected parent. The
    /// owning admission transition must still check current policy, generation,
    /// model compatibility and applicable stops before granting mining effects.
    pub fn read_quorum(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        accepted: Hash64,
        vote: Vote,
        rows: &[AdmissionSignature<'_>],
    ) -> io::Result<Vote> {
        let epoch = stable_import_epoch(native)?;
        if native.get_sink() != parent {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.check_registered(native, parent)?;
        let digest = self.quorum_marker(vote, rows)?;
        let included = if self.common {
            native.palw_common_admission_decision(parent, accepted)?.is_some_and(|row| row.anchor == self.anchor && row.marker == digest && row.yes == (vote == Vote::Yes))
        } else if self.ballot_ledger {
            native
                .palw_mad2_verified_ballot(parent, self.roster.network(), accepted)
                .map_err(io::Error::other)?
                .is_some_and(|row| row.anchor == self.anchor && row.marker == digest && row.yes == (vote == Vote::Yes))
        } else {
            native.is_chain_ancestor_of(self.anchor, accepted).map_err(io::Error::other)?
                && native.is_chain_ancestor_of(accepted, parent).map_err(io::Error::other)?
                && native.get_header(accepted).map_err(io::Error::other)?.daa_score < self.deadline
                && native.palw_coinbase_commits_to(self.roster.network(), accepted, &digest).map_err(io::Error::other)?
        };
        if self.anchor == accepted || !included {
            return Err(invalid("MAD2 quorum absent from selected history or outside deadline"));
        }
        if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(vote)
    }
}

fn sign_reserved(
    directory: &std::path::Path, vote_key: [u8; 64], slot: u32, key: &MLDSA87KeyPair,
    ballot: [u8; 64], domain: &[u8], randomness: [u8; 32],
) -> io::Result<MLDSA87Signature> {
    use std::{
        fs::File,
        io::{Read, Write},
        os::unix::fs::MetadataExt,
    };
    let dir = File::open(directory)?;
    crate::monetary_material::try_exclusive_lease(&dir)?;
    use super::signed_original;
    let name = format!("mad2-{}-{slot}", Hash64::from_bytes(vote_key));
    let path = directory.join(&name);
    let signature_path = path.with_extension("sig");
    // A lone historical digest and a lost signed vote are indistinguishable.
    // Never synthesize either half of an incomplete journal.
    if !signed_original::missing(&path.with_extension("sig.pending"))? {
        return Err(invalid("SigningStateUncertain: incomplete MAD2 publication"));
    }
    if signed_original::missing(&path)? {
        signed_original::unused(directory, &name, !signed_original::missing(&signature_path)?)?;
    }
    let (mut record, fresh) = match super::options().create_new(true).open(&path) {
        Ok(new) => (new, true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (super::options().open(&path)?, false),
        Err(e) => return Err(e),
    };
    if fresh {
        record.write_all(&ballot)?;
    } else {
        let mut saved = [0; 64];
        if !record.metadata()?.is_file() || record.metadata()?.len() != 64 {
            return Err(invalid("incomplete MAD2 vote reservation"));
        }
        record.read_exact(&mut saved)?;
        if saved != ballot {
            return Err(invalid("conflicting MAD2 vote reservation"));
        }
    }
    record.sync_all()?;
    dir.sync_all()?;
    // Retain legacy complete pairs under the same filenames and domains.
    let sig = match super::options().open(&signature_path) {
        Ok(mut file) => {
            let mut bytes = [0; kaspa_consensus_core::palw_tb1::panel_reply_carrier::PANEL_REPLY_SIGNATURE_BYTES];
            let metadata = file.metadata()?;
            if !metadata.is_file() || metadata.len() != bytes.len() as u64 {
                return Err(invalid("invalid saved MAD2 signature file"));
            }
            file.read_exact(&mut bytes)?;
            MLDSA87Signature::new(bytes)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            signed_original::unused(directory, &name, !fresh)?;
            signed_original::begin(directory, &name, &ballot)?;
            let sig = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &ballot, domain, randomness)
                .map_err(|_| invalid("MAD2 ballot signing failed"))?;
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&key.verification_key, &ballot, domain, &sig).map_err(|_| invalid("MAD2 signer key mismatch"))?;
            super::successor_dealer::common::retain_once(directory, &format!("{name}.sig"), sig.as_slice())?;
            sig
        }
        Err(error) => return Err(error),
    };
    dir.sync_all()?;
    kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&key.verification_key, &ballot, domain, &sig).map_err(|_| invalid("MAD2 signer key mismatch"))?;
    signed_original::pin(directory, &name, &ballot, sig.as_slice())?;
    let saved = record.metadata()?;
    let named = std::fs::symlink_metadata(path)?;
    if (saved.dev(), saved.ino()) != (named.dev(), named.ino()) {
        return Err(invalid("MAD2 vote reservation replaced"));
    }
    Ok(sig)
}

#[cfg(test)]
mod original_tests {
    use super::*;
    use std::fs;

    #[test]
    fn verified_legacy_vote_replays_identical_bytes_and_never_replaces_a_lost_half() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let key = ml_dsa_87::generate_key_pair([7; 32]);
        let lock = [3; 64];
        let ballot = [4; 64];
        let name = format!("mad2-{}-1", Hash64::from_bytes(lock));
        let path = dir.join(&name);
        let sig = path.with_extension("sig");
        let cast = |body, n| sign_reserved(dir, lock, 1, &key, body, SIGN_DOMAIN, [n; 32]);
        let first = cast(ballot, 5).unwrap();
        assert_eq!(cast(ballot, 6).unwrap().as_slice(), first.as_slice());
        assert!(cast([9; 64], 7).is_err());
        for suffix in ["signing-v1", "issued-v1"] {
            fs::remove_file(dir.join(format!("{name}.{suffix}"))).unwrap();
        }
        assert_eq!(cast(ballot, 8).unwrap().as_slice(), first.as_slice());
        fs::remove_file(&sig).unwrap();
        assert!(cast(ballot, 9).is_err());
        assert!(!sig.exists());
        fs::remove_file(&path).unwrap();
        assert!(cast([8; 64], 10).is_err());
        assert!(!path.exists());
        fs::write(&sig, first.as_slice()).unwrap();
        assert!(cast(ballot, 11).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn legacy_digest_only_or_staged_signature_stays_quarantined() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let key = ml_dsa_87::generate_key_pair([7; 32]);
        let name = format!("mad2-{}-0", Hash64::from_bytes([3; 64]));
        let path = dir.join(name);
        let cast = || sign_reserved(dir, [3; 64], 0, &key, [4; 64], SIGN_DOMAIN, [9; 32]);
        fs::write(&path, [4; 64]).unwrap();
        assert!(cast().is_err());
        assert!(!path.with_extension("sig").exists());
        fs::remove_file(&path).unwrap();
        fs::write(path.with_extension("sig.pending"), [0; 12]).unwrap();
        assert!(cast().is_err());
        assert!(!path.exists());
    }
}
