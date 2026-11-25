//! Isolated RFC-0067 ballot evidence. The assigned profile authenticates the
//! enrollment from selected-parent state. Legacy profiles use local enrollment.
mod publication;
pub use publication::{PublishedAdmissionVote, read_assigned_qf1_work_vote, read_published_qf1_work_vote};

use super::{invalid, stable_import_epoch};
use kaspa_consensus_core::palw_qf1::readout_court::ReadoutRegistration;
use kaspa_consensus_core::{Hash64, api::ConsensusApi, palw_attempt_v2::palw_network_domain_v2_for};
use libcrux_ml_dsa::ml_dsa_65::{self, MLDSA65KeyPair, MLDSA65Signature, MLDSA65VerificationKey};
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

pub const SIGN_DOMAIN: &[u8] = b"MISAKA/private/MAD2/MODEL_ADMISSION/ballot/v1";

pub struct AdmissionRoster<'a> {
    pub chain_id: &'a str,
    pub genesis: Hash64,
    pub epoch: u64,
    pub keys: &'a [MLDSA65VerificationKey],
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

/// A newly proposed fork model and an existing additional model seeking fork
/// designation have different origins. Neither origin confers genesis privileges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[borsh(use_discriminant = true)]
#[repr(u8)]
pub enum ModelClass {
    Additional = 1,
    ForkDesignated = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Vote {
    No = 0,
    Yes = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Proposal {
    pub id: Hash64,
    pub descriptor: Hash64,
    pub kernel_contract: Hash64,
    pub requested: ModelClass,
    pub origin: ModelClass,
    pub policy: Hash64,
    pub policy_version: u64,
    pub generation: u64,
    pub deadline_exclusive: u64,
}

impl Proposal {
    pub fn commitment(&self, enrollment_block: Hash64, roster: [u8; 64]) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(b"MISAKA/private/MAD2/MODEL_ADMISSION/proposal/v1")
            .chain_update(enrollment_block.as_bytes())
            .chain_update(roster)
            .chain_update(self.id.as_bytes())
            .chain_update(self.descriptor.as_bytes())
            .chain_update(self.kernel_contract.as_bytes())
            .chain_update([self.requested as u8, self.origin as u8])
            .chain_update(self.policy.as_bytes())
            .chain_update(self.policy_version.to_be_bytes())
            .chain_update(self.generation.to_be_bytes())
            .chain_update(self.deadline_exclusive.to_be_bytes())
            .finalize()
            .into()
    }
}

pub struct AdmissionSignature<'a> {
    pub slot: u32,
    pub signature: &'a MLDSA65Signature,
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
    registered: Option<(&'a ReadoutRegistration, &'a [u8], Hash64)>,
}

impl<'a> OpenProposal<'a> {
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
        if !assigned
            || digest != enrollment.authorized_marker
            || before == anchor
            || !native.is_chain_ancestor_of(before, anchor).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(anchor, tip).map_err(io::Error::other)?
            || !native.palw_coinbase_commits_to(roster.network(), anchor, &marker).map_err(io::Error::other)?
            || native.get_header(anchor).map_err(io::Error::other)?.daa_score >= proposal.deadline_exclusive
        {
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
        Ok(Self { roster, anchor, proposal: marker, vote_key, deadline: proposal.deadline_exclusive, registered: None })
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
        Sha3_512::new()
            .chain_update(SIGN_DOMAIN)
            .chain_update(self.proposal)
            .chain_update(self.anchor.as_bytes())
            .chain_update([decision as u8])
            .finalize()
            .into()
    }

    /// Reserve the exact ballot outside chain undo before returning its signature.
    /// The signer must retain the same durable directory across process restarts.
    /// Loss or rollback of that directory destroys the local anti-equivocation guarantee.
    pub fn sign_vote(
        &self,
        native: &dyn ConsensusApi,
        directory: &std::path::Path,
        slot: u32,
        key: &MLDSA65KeyPair,
        decision: Vote,
        randomness: [u8; 32],
    ) -> io::Result<MLDSA65Signature> {
        use std::{
            fs::File,
            io::{Read, Write},
            os::unix::fs::MetadataExt,
        };
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        if self.roster.keys.get(slot as usize).map(|k| k.as_slice()) != Some(key.verification_key.as_slice())
            || !native.is_chain_ancestor_of(self.anchor, tip).map_err(io::Error::other)?
            || !native.palw_coinbase_commits_to(self.roster.network(), self.anchor, &self.proposal).map_err(io::Error::other)?
            || native.get_header(tip).map_err(io::Error::other)?.daa_score >= self.deadline
        {
            return Err(invalid("MAD2 signing slot or proposal is not current"));
        }
        self.check_registered(native, tip)?;
        let ballot = self.ballot(decision);
        let dir = File::open(directory)?;
        crate::monetary_material::try_exclusive_lease(&dir)?;
        let path = directory.join(format!("mad2-{}-{slot}", Hash64::from_bytes(self.vote_key)));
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
        let sig =
            ml_dsa_65::sign(&key.signing_key, &ballot, SIGN_DOMAIN, randomness).map_err(|_| invalid("MAD2 ballot signing failed"))?;
        ml_dsa_65::verify(&key.verification_key, &ballot, SIGN_DOMAIN, &sig).map_err(|_| invalid("MAD2 signer key mismatch"))?;
        let saved = record.metadata()?;
        let named = std::fs::symlink_metadata(path)?;
        if (saved.dev(), saved.ino()) != (named.dev(), named.ino()) {
            return Err(invalid("MAD2 vote reservation replaced"));
        }
        if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(sig)
    }

    pub fn quorum_marker(&self, vote: Vote, rows: &[AdmissionSignature<'_>]) -> io::Result<[u8; 64]> {
        let n = self.roster.keys.len();
        if rows.len() < n - self.roster.fault_budget as usize || rows.len() > n {
            return Err(invalid("MAD2 admission quorum"));
        }
        let ballot = self.ballot(vote);
        let mut h = Sha3_512::new().chain_update(b"MISAKA/private/MAD2/MODEL_ADMISSION/quorum/v1").chain_update(ballot);
        let mut prior = None;
        for row in rows {
            let key = self.roster.keys.get(row.slot as usize).ok_or_else(|| invalid("unknown MAD2 admission slot"))?;
            if prior.is_some_and(|slot| slot >= row.slot) {
                return Err(invalid("duplicate or unordered MAD2 admission slot"));
            }
            ml_dsa_65::verify(key, &ballot, SIGN_DOMAIN, row.signature).map_err(|_| invalid("invalid MAD2 ballot signature"))?;
            h.update(row.slot.to_be_bytes());
            h.update(row.signature.as_slice());
            prior = Some(row.slot);
        }
        Ok(h.finalize().into())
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
        if self.anchor == accepted
            || !native.is_chain_ancestor_of(self.anchor, accepted).map_err(io::Error::other)?
            || !native.is_chain_ancestor_of(accepted, parent).map_err(io::Error::other)?
            || native.get_header(accepted).map_err(io::Error::other)?.daa_score >= self.deadline
            || !native.palw_coinbase_commits_to(self.roster.network(), accepted, &digest).map_err(io::Error::other)?
        {
            return Err(invalid("MAD2 quorum absent from selected history or outside deadline"));
        }
        if native.get_sink() != parent || stable_import_epoch(native)? != epoch {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(vote)
    }
}
