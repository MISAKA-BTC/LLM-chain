//! Candidate common-duty publication gate. A profile must explicitly select it at registration.
use super::{rebootstrap::RecoveryPurpose, signatures};
use crate::{Hash64, api::ConsensusApi, palw_state_v2::PalwChainStateV2};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub const DOMAIN: &[u8] = b"MISAKA/TB1/common-duty/short-freeze/v1";
pub const TAG: &[u8; 8] = b"TB1SFR01";
pub const VOTE_BYTES: usize = 1 + 4627;
const MESSAGE_BYTES: usize = 6 * 64 + 1;
pub const CERTIFICATE_BYTES: usize = TAG.len() + MESSAGE_BYTES + 3 * VOTE_BYTES;

/// Publication authority selected by the original assignment. A missing short certificate
/// is an error even when the close also satisfies the legacy depth.
pub enum ReleaseAuthority {
    NativeFinality,
    ShortCertificate(Hash64),
}

impl ReleaseAuthority {
    pub fn at_close(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        source: &super::common_role::RoleSource,
        purpose: RecoveryPurpose,
        close: Hash64,
        freeze: Hash64,
    ) -> io::Result<Self> {
        let super::common_role::RoleSource::Common(epoch) = source else { return Ok(Self::NativeFinality) };
        if !epoch.requires_short_freeze(params)? {
            return Ok(Self::NativeFinality);
        }
        Self::from_receipt(state.tb1_short_freeze(epoch.round_ref(purpose))?, close, freeze)
    }

    fn from_receipt(receipt: Option<[Hash64; 3]>, close: Hash64, freeze: Hash64) -> io::Result<Self> {
        match receipt {
            Some([block, accepted_close, id]) if accepted_close == close && id == freeze && block != close => {
                Ok(Self::ShortCertificate(block))
            }
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "missing matching short freeze certificate before release")),
        }
    }
}

#[derive(Clone)]
pub struct VerifiedFreeze {
    pub(crate) round: Hash64,
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) close: Hash64,
    pub(crate) freeze_id: Hash64,
}

/// Supplied by the selected native close and its assignment, never by the certificate.
#[derive(Clone)]
pub struct ShortFreeze {
    pub network: Hash64,
    pub ruleset: Hash64,
    pub assignment: Hash64,
    pub purpose: RecoveryPurpose,
    pub round: Hash64,
    pub close: Hash64,
    pub freeze_id: Hash64,
}

impl ShortFreeze {
    pub fn message(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(MESSAGE_BYTES);
        for value in [self.network, self.ruleset, self.assignment] {
            bytes.extend_from_slice(value.as_byte_slice());
        }
        bytes.push(self.purpose.ordinal() as u8);
        for value in [self.round, self.close, self.freeze_id] {
            bytes.extend_from_slice(value.as_byte_slice());
        }
        bytes
    }

    /// Build the candidate from the same authenticated close and qualification as the later release.
    pub fn assemble(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        purpose: RecoveryPurpose,
        close: Hash64,
        votes: [&[u8]; 3],
    ) -> io::Result<Vec<u8>> {
        let (statement, epoch) = Self::selected(params, state, purpose, close)?;
        Self::check_selected_signing_window(state, &statement)?;
        statement.assemble_votes(votes, &epoch.keys)
    }

    /// Bind a node's event packet to the signer's own source opening and retained original votes.
    /// The current capacity decision is independently made against the selected post-tip state.
    pub fn authenticate_event_votes(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        purpose: RecoveryPurpose,
        close: Hash64,
        packets: &[Vec<u8>],
        payload: &[u8],
    ) -> io::Result<()> {
        let (statement, epoch) = Self::selected(params, state, purpose, close)?;
        if purpose == RecoveryPurpose::Role || !state.tb1_event_service(statement.assignment)? {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let same = match packets {
            [certificate] => certificate.as_slice() == payload,
            [a, b, c] => statement.assemble_votes([a.as_slice(), b.as_slice(), c.as_slice()], &epoch.keys)? == payload,
            _ => false,
        };
        if !same {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "node substituted the retained TB1 votes"));
        }
        statement.verify_packet(&epoch.keys, payload)
    }

    /// Prepare only an opt-in event certificate, at the actual current virtual
    /// coordinates. Opening the votes never manufactures a holder signature.
    pub fn prepare_event_certificate(
        params: &crate::config::params::Params,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        purpose: RecoveryPurpose,
        close: Hash64,
        blue: u64,
        daa: u64,
        packets: &[Vec<u8>],
    ) -> io::Result<Vec<u8>> {
        let (statement, epoch) = Self::selected(params, state, purpose, close)?;
        if purpose == RecoveryPurpose::Role || !state.tb1_event_service(statement.assignment)? {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let payload = match packets {
            [certificate] if certificate.len() == CERTIFICATE_BYTES => certificate.clone(),
            [a, b, c] => statement.assemble_votes([a.as_slice(), b.as_slice(), c.as_slice()], &epoch.keys)?,
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        let parent = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.block;
        let verified = Self::verify_at_parent(params, native, state, parent, Hash64::default(), blue, daa, &payload)?;
        if verified.round != statement.round || verified.close != close || verified.freeze_id != statement.freeze_id {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "short freeze packet belongs to another statement"));
        }
        Ok(payload)
    }

    fn check_selected_signing_window(state: &PalwChainStateV2, statement: &Self) -> io::Result<()> {
        let point = state.last_point().ok_or_else(|| io::Error::other("missing TB1 signing point"))?;
        let blue = point.blue_score.checked_add(1).ok_or_else(|| io::Error::other("TB1 signing blue overflow"))?;
        if !state.tb1_service_permits_at(
            statement.assignment,
            statement.purpose,
            super::split_windows::Service::ShortFreeze,
            blue,
            point.daa_score,
        )? {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "TB1 freeze vote is outside its signed service window"));
        }
        Ok(())
    }

    fn selected(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        purpose: RecoveryPurpose,
        close: Hash64,
    ) -> io::Result<(Self, super::vss_public::successor_ready::CommonVssEpoch)> {
        let bad = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
        let policy = params
            .palw_tb1_stage_capacity_policy()
            .filter(|p| p.short_freeze)
            .ok_or_else(|| bad("short freeze policy inactive"))?
            .id();
        let selected = super::release_batch_carrier::selected_release(state, purpose, close)?;
        let super::common_role::RoleSource::Common(epoch) = selected.source else {
            return Err(bad("short freeze requires a common duty assignment"));
        };
        if epoch.capacity_policy != Some(policy) || state.tb1_short_freeze(selected.round_ref)?.is_some() {
            return Err(bad("missing signed capacity reservation or round already certified"));
        }
        let statement = Self {
            network: params.genesis.hash,
            ruleset: policy,
            assignment: epoch.assignment,
            purpose,
            round: selected.round_ref,
            close,
            freeze_id: Hash64::from_bytes(selected.freeze_id),
        };
        Ok((statement, epoch))
    }

    fn assemble_votes(&self, mut votes: [&[u8]; 3], keys: &[[u8; 2592]; 4]) -> io::Result<Vec<u8>> {
        if votes.iter().any(|vote| vote.len() != VOTE_BYTES) {
            return Err(io::Error::other("incorrect short freeze vote length"));
        }
        votes.sort_unstable_by_key(|vote| vote[0]);
        let mut payload = Vec::with_capacity(CERTIFICATE_BYTES);
        payload.extend_from_slice(TAG);
        payload.extend_from_slice(&self.message());
        for vote in votes {
            payload.extend_from_slice(vote);
        }
        self.verify_packet(keys, &payload)?;
        Ok(payload)
    }

    /// Confirm at least three selected-parent edges; blue score alone does not count edges.
    pub fn check_depth(&self, native: &dyn ConsensusApi, parent: Hash64, event: bool) -> io::Result<()> {
        if self.depth_reached(native, parent, event)? {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidData, "short TB1 close lacks selected depth"))
        }
    }

    pub fn depth_reached(&self, native: &dyn ConsensusApi, parent: Hash64, event: bool) -> io::Result<bool> {
        let min_daa = if event && !matches!(self.purpose, RecoveryPurpose::Role) { 0 } else { MIN_DAA_DEPTH };
        depth_reached(native, self.close, parent, min_daa)
    }

    /// The short profile pins the assignment and every operational key on the
    /// same stable history. Voters and the accepting node use the same cut.
    pub fn cohort_is_stable(
        &self,
        native: &dyn ConsensusApi,
        epoch: &super::vss_public::successor_ready::CommonVssEpoch,
        pruning: Hash64,
        authenticated_policy: Option<Hash64>,
    ) -> io::Result<bool> {
        if self.assignment != epoch.assignment
            || epoch.capacity_policy != Some(self.ruleset)
            || self.round != epoch.round_ref(self.purpose)
        {
            return Ok(false);
        }
        if epoch.uses_authenticated_policy(authenticated_policy)? {
            return epoch.authenticated_at(native, self.close);
        }
        for origin in epoch.key_blocks.iter().chain(std::iter::once(&epoch.activated_at)) {
            if !native.is_chain_ancestor_of(*origin, pruning).map_err(io::Error::other)?
                || !native.is_chain_ancestor_of(*origin, self.close).map_err(io::Error::other)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Only purpose and close are lookup hints. Every signed byte is reconstructed at the selected parent.
    pub fn verify_at_parent(
        params: &crate::config::params::Params,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        parent: Hash64,
        block: Hash64,
        blue: u64,
        daa: u64,
        payload: &[u8],
    ) -> io::Result<VerifiedFreeze> {
        let bad = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
        if payload.len() != CERTIFICATE_BYTES || !payload.starts_with(TAG) || state.last_point().is_none_or(|p| p.block != parent) {
            return Err(bad("invalid short freeze carrier or parent"));
        }
        let wire = &payload[TAG.len()..];
        let purpose = *RecoveryPurpose::ORDERED.get(usize::from(wire[192])).ok_or_else(|| bad("invalid short freeze purpose"))?;
        let close = Hash64::from_bytes(wire[257..321].try_into().unwrap());
        let (statement, epoch) = Self::selected(params, state, purpose, close)?;
        let schedule = &epoch.plan.rounds[purpose.ordinal() as usize];
        let event = !matches!(purpose, RecoveryPurpose::Role) && state.tb1_event_service(epoch.assignment)?;
        if daa >= schedule.deadline_exclusive_daa
            || (!event && daa < schedule.release_from_daa)
            || !super::common_role::handover::generation::receipt::permits(
                params,
                state,
                epoch.assignment,
                purpose,
                super::split_windows::Service::ShortFreeze,
                blue,
                daa,
            )?
            || !state.tb1_service_permits_at(epoch.assignment, purpose, super::split_windows::Service::ShortFreeze, blue, daa)?
        {
            return Err(bad("short freeze certificate outside original window"));
        }
        statement.check_depth(native, parent, event)?;
        let pruning = native.get_header(parent).map_err(io::Error::other)?.pruning_point;
        let authenticated = params.palw_tb1_stage_capacity_policy().filter(|p| p.authenticated_handover).map(|p| p.id());
        if !statement.cohort_is_stable(native, &epoch, pruning, authenticated)? {
            return Err(bad("short freeze roster or keys not fixed before close"));
        }
        statement.verify_packet(&epoch.keys, payload)?;
        Ok(VerifiedFreeze { round: statement.round, block, parent, close, freeze_id: statement.freeze_id })
    }

    pub fn verify_vote(&self, keys: &[[u8; 2592]; 4], seat: usize, vote: &[u8]) -> io::Result<()> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 freeze approval");
        let key = keys.get(seat).ok_or_else(invalid)?;
        if vote.len() != VOTE_BYTES
            || usize::from(vote[0]) != seat
            || !signatures::verify(&MLDSA87VerificationKey::new(*key), &vote[1..], &self.message(), DOMAIN)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn packet_from_votes(&self, keys: &[[u8; 2592]; 4], votes: [Option<&[u8]>; 4]) -> io::Result<Option<Vec<u8>>> {
        let mut packet = Vec::with_capacity(CERTIFICATE_BYTES);
        packet.extend_from_slice(TAG);
        packet.extend_from_slice(&self.message());
        for (seat, vote) in votes.into_iter().enumerate() {
            if let Some(vote) = vote {
                if self.verify_vote(keys, seat, vote).is_ok() {
                    packet.extend_from_slice(vote);
                    if packet.len() == CERTIFICATE_BYTES {
                        return Ok(Some(packet));
                    }
                }
            }
        }
        Ok(None)
    }

    pub fn verify_for_funding(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        purpose: RecoveryPurpose,
        close: Hash64,
        certificate: &[u8],
    ) -> io::Result<()> {
        let (statement, epoch) = Self::selected(params, state, purpose, close)?;
        Self::check_selected_signing_window(state, &statement)?;
        statement.verify_packet(&epoch.keys, certificate)
    }

    pub fn verify_packet(&self, keys: &[[u8; 2592]; 4], certificate: &[u8]) -> io::Result<()> {
        let message = self.message();
        let votes = certificate
            .strip_prefix(TAG.as_slice())
            .and_then(|p| p.strip_prefix(message.as_slice()))
            .filter(|v| v.len() == 3 * VOTE_BYTES)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "incorrect TB1 freeze statement or quorum"))?;
        let mut last = None;
        for vote in votes.chunks_exact(VOTE_BYTES) {
            let seat = vote[0];
            if seat >= 4 || last.is_some_and(|previous| seat <= previous) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 freeze signer order"));
            }
            self.verify_vote(keys, usize::from(seat), vote)?;
            last = Some(seat);
        }
        Ok(())
    }
}

pub(super) const MIN_SELECTED_EDGES: u64 = 3;
pub(super) const MIN_DAA_DEPTH: u64 = 1;

pub(crate) fn check_selected_depth(native: &dyn ConsensusApi, close_block: Hash64, parent: Hash64) -> io::Result<()> {
    selected_depth_with_daa(native, close_block, parent, MIN_DAA_DEPTH)
}

fn selected_depth_with_daa(native: &dyn ConsensusApi, close_block: Hash64, parent: Hash64, min_daa: u64) -> io::Result<()> {
    if depth_reached(native, close_block, parent, min_daa)? {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, "short TB1 close lacks selected depth"))
    }
}

fn depth_reached(native: &dyn ConsensusApi, close_block: Hash64, parent: Hash64, min_daa: u64) -> io::Result<bool> {
    let close = native.get_header(close_block).map_err(io::Error::other)?;
    let tip = native.get_header(parent).map_err(io::Error::other)?;
    if tip.blue_score.checked_sub(close.blue_score).is_none_or(|n| n < MIN_SELECTED_EDGES)
        || tip.daa_score.checked_sub(close.daa_score).is_none_or(|n| n < min_daa)
    {
        return Ok(false);
    }
    let mut cursor = parent;
    for _ in 0..MIN_SELECTED_EDGES {
        cursor = native.get_ghostdag_data(cursor).map_err(io::Error::other)?.selected_parent;
    }
    Ok(cursor == close_block || native.is_chain_ancestor_of(close_block, cursor).map_err(io::Error::other)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;

    #[test]
    fn unchanged_daa_requires_three_actual_selected_edges_in_event_mode() {
        use crate::{
            block::Block,
            config::genesis::PALW_T12_GENESIS,
            errors::consensus::{ConsensusError, ConsensusResult},
            header::Header,
            trusted::ExternalGhostdagData,
        };
        use std::sync::Arc;
        struct History(Vec<(Arc<Header>, Hash64)>);
        impl ConsensusApi for History {
            fn get_header(&self, id: Hash64) -> ConsensusResult<Arc<Header>> {
                self.0.iter().find(|(head, _)| head.hash == id).map(|(head, _)| head.clone()).ok_or(ConsensusError::MissingData(id))
            }
            fn get_ghostdag_data(&self, id: Hash64) -> ConsensusResult<ExternalGhostdagData> {
                let (head, parent) = self.0.iter().find(|(head, _)| head.hash == id).ok_or(ConsensusError::MissingData(id))?;
                Ok(ExternalGhostdagData {
                    blue_score: head.blue_score,
                    blue_work: head.blue_work,
                    selected_parent: *parent,
                    mergeset_blues: Vec::new(),
                    mergeset_reds: Vec::new(),
                    blues_anticone_sizes: Default::default(),
                })
            }
            fn is_chain_ancestor_of(&self, ancestor: Hash64, mut block: Hash64) -> ConsensusResult<bool> {
                while block != ancestor && block != Hash64::default() {
                    block = self.get_ghostdag_data(block)?.selected_parent;
                }
                Ok(block == ancestor)
            }
        }
        let base = Block::from(&PALW_T12_GENESIS);
        let mut nodes = vec![];
        let mut previous = Hash64::default();
        for blue in [4, 6, 7, 9] {
            let mut head = (*base.header).clone();
            head.blue_score = blue;
            head.daa_score = 4;
            head.parents_by_level = vec![vec![previous]].try_into().unwrap();
            head.finalize();
            nodes.push((Arc::new(head), previous));
            previous = nodes.last().unwrap().0.hash;
        }
        let close = nodes[0].0.hash;
        let two = nodes[2].0.hash;
        let three = nodes[3].0.hash;
        let history = History(nodes);
        assert!(check_selected_depth(&history, close, three).is_err());
        assert!(selected_depth_with_daa(&history, close, two, 0).is_err());
        selected_depth_with_daa(&history, close, three, 0).unwrap();
        assert!(!depth_reached(&history, close, two, 0).unwrap());
        assert!(depth_reached(&history, close, three, 0).unwrap());
        assert!(depth_reached(&history, Hash64::from_u64_word(100), three, 0).is_err());
    }

    #[test]
    fn release_authority_requires_original_close_and_commitment() {
        let id = Hash64::from_u64_word;
        let (block, close, freeze) = (id(4), id(3), id(2));
        for receipt in [None, Some([block, id(1), freeze]), Some([block, close, id(1)]), Some([close, close, freeze])] {
            assert!(ReleaseAuthority::from_receipt(receipt, close, freeze).is_err());
        }
        assert!(matches!(ReleaseAuthority::from_receipt(Some([block, close, freeze]), close, freeze),
            Ok(ReleaseAuthority::ShortCertificate(b)) if b == block));
    }

    fn signed_freeze() -> (ShortFreeze, [[u8; 2592]; 4], Vec<u8>) {
        let id = Hash64::from_u64_word;
        let freeze = ShortFreeze {
            network: id(1),
            ruleset: id(2),
            assignment: id(3),
            purpose: RecoveryPurpose::Exec,
            round: id(4),
            close: id(5),
            freeze_id: id(6),
        };
        let keys = [1, 2, 3, 4].map(|i| ml_dsa_87::generate_key_pair([i; 32]));
        let mut cert = TAG.to_vec();
        let message = freeze.message();
        cert.extend_from_slice(&message);
        let public = keys.each_ref().map(|k| k.verification_key.as_slice().try_into().unwrap());
        for seat in [0, 2, 3] {
            cert.push(seat);
            cert.extend_from_slice(ml_dsa_87::sign(&keys[seat as usize].signing_key, &message, DOMAIN, [0; 32]).unwrap().as_slice());
        }
        assert_eq!(cert.len(), CERTIFICATE_BYTES);
        (freeze, public, cert)
    }

    #[test]
    #[ignore = "manual TB1 capacity measurement"]
    fn measure_short_freeze87_certificate() {
        use std::{hint::black_box, time::Instant};
        let (freeze, public, cert) = signed_freeze();
        freeze.verify_packet(&public, &cert).unwrap();
        let mut wrong_last_signer = public;
        wrong_last_signer.swap(1, 3);
        assert!(freeze.verify_packet(&wrong_last_signer, &cert).is_err());
        for sample in 0..5 {
            let start = Instant::now();
            for _ in 0..32 {
                freeze.verify_packet(black_box(&public), black_box(&cert)).unwrap();
            }
            let elapsed = start.elapsed();
            println!(
                "short_freeze87 sample={sample} certificates=32 signatures=96 elapsed_ns={} debug_assertions={}",
                elapsed.as_nanos(),
                cfg!(debug_assertions)
            );
        }
    }

    #[test]
    fn exactly_three_ordered_seats_approve_one_statement() {
        let (mut freeze, public, mut cert) = signed_freeze();
        let id = Hash64::from_u64_word;
        let message = freeze.message();
        let rows: Vec<_> = cert[TAG.len() + message.len()..].chunks_exact(VOTE_BYTES).collect();
        assert_eq!(freeze.assemble_votes([rows[2], rows[0], rows[1]], &public).unwrap(), cert);
        assert!(freeze.assemble_votes([rows[0], rows[2], rows[0]], &public).is_err());
        assert!(freeze.assemble_votes([rows[0], rows[1], &rows[2][..3]], &public).is_err());
        assert!(freeze.verify_packet(&public, &cert).is_ok());
        assert!(freeze.verify_packet(&public, &cert[..cert.len() - VOTE_BYTES]).is_err());
        let mut available = [Some(rows[0]), Some(rows[2]), Some(rows[1]), Some(rows[2])];
        assert_eq!(freeze.packet_from_votes(&public, available).unwrap().unwrap(), cert);
        available[0] = None;
        assert!(freeze.packet_from_votes(&public, available).unwrap().is_none());
        let second = TAG.len() + message.len() + VOTE_BYTES;
        cert[second] = 0;
        assert!(freeze.verify_packet(&public, &cert).is_err());
        cert[second] = 2;
        freeze.purpose = RecoveryPurpose::Panel;
        assert!(freeze.verify_packet(&public, &cert).is_err());
        freeze.purpose = RecoveryPurpose::Exec;
        freeze.close = id(7);
        cert[TAG.len()..TAG.len() + message.len()].copy_from_slice(&freeze.message());
        assert!(freeze.verify_packet(&public, &cert).is_err());
    }
}
