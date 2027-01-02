//! GC2-only TB1 publication over the existing native signed release reader.
//! The caller owns GC2 opt-in, authorization and selected-state admission.
//! Nothing here registers a purpose in the legacy TB1 wire codec.

use super::*;
pub mod freeze_consent;
use crate::palw_gc2::{
    CertificationSubject, WorkContext,
    attestation::FrozenSelection,
    draw::{DrawPolicy, SeedMaterial},
};
use borsh::{BorshDeserialize, BorshSerialize};
use freeze_consent::{FreezeConsentStatement, VerifiedFreezeConsent};

/// A separate GC2 VSS RoundRef. The native GC2 owner authorizes the finite
/// slot, roster and schedule before dealer material is sampled.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct GateCRound {
    pub network: Hash64,
    pub genesis: Hash64,
    pub profile: Hash64,
    pub authorization: Hash64,
    pub slot: Hash64,
    pub roster_root: Hash64,
    pub close_blue_score: u64,
    pub release_from_daa: u64,
    pub deadline_exclusive_daa: u64,
}

impl GateCRound {
    /// Dealer funding retains its narrower scope. It can service a full GC2
    /// contract only when the installed profile pins that exact descriptor.
    pub fn check_protocol_scope(&self, profile: crate::palw_gc2::profile::Gc2Profile, work: &WorkContext) -> io::Result<()> {
        if self.profile != profile.dealer_id()
            || work.protocol_profile != profile.id()
            || self.network != work.network_id
            || self.genesis != work.genesis_hash
            || profile.manifest().network != work.network_id
            || profile.manifest().genesis != work.genesis_hash
        {
            return Err(invalid("GC2 dealer and full work scopes differ from the installed contract"));
        }
        Ok(())
    }

    /// Canonical transition coordinate used by both the native freeze writer
    /// and the historical release verifier. This is not an arrival timestamp.
    pub fn freeze_position(&self, daa: u64, blue: u64) -> io::Result<u64> {
        self.freeze_position_for_contract(daa, blue, false)
    }

    pub(crate) fn freeze_position_for_contract(&self, daa: u64, blue: u64, conditional: bool) -> io::Result<u64> {
        if daa >= self.release_from_daa || blue > self.close_blue_score || (!conditional && blue != self.close_blue_score) {
            return Err(invalid("GC2 freeze is outside its signed close horizon"));
        }
        position(daa, blue, 3)
    }

    pub fn round_ref(&self) -> io::Result<Hash64> {
        commit(b"MISAKA/PALW/GC2/TB1/gate-c-round/v1", self)
    }

    pub fn prepared_source(&self, qualified: &Tb1Qualification<'_>) -> io::Result<SeedMaterial> {
        let session = self.round_ref()?;
        let material = Hash64::from_bytes(qualified.root());
        if qualified.round_ref() != session.as_byte_slice()
            || qualified.roster().root().ok() != Some(self.roster_root.as_bytes())
            || self.deadline_exclusive_daa <= self.release_from_daa
            || [self.network, self.genesis, self.profile, self.authorization, self.slot, material].contains(&Hash64::default())
        {
            return Err(invalid("different GC2 TB1 qualification or schedule"));
        }
        Ok(SeedMaterial { session, material })
    }

    pub fn preparation_commitment(&self, qualified: &Tb1Qualification<'_>) -> io::Result<Hash64> {
        let source = self.prepared_source(qualified)?;
        commit(b"MISAKA/PALW/GC2/TB1/gate-c-preparation/v1", &(source, self.authorization))
    }

    /// Freeze is created with the selected parent's known hash. The parent
    /// already contains the accepted Original and its qualifying G14 result.
    pub fn freeze_commitment(
        &self,
        qualified: &Tb1Qualification<'_>,
        selection: &FrozenSelection,
        context: GateCHistory,
        parent: Hash64,
    ) -> io::Result<Hash64> {
        let source = self.prepared_source(qualified)?;
        let selection_id = selection.selection_id().map_err(|_| invalid("invalid GC2 frozen selection encoding"))?;
        commit(b"MISAKA/PALW/GC2/TB1/gate-c-freeze/v1", &(source, selection_id, context, parent))
    }
}

/// Pinned blocks supplied by the owning ledger from accepted state. The
/// publication gate verifies their order and both committed native bodies.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct GateCHistory {
    pub preparation: Hash64,
    pub original: Hash64,
    pub g14: Hash64,
}

/// Read from GC2's selected registration and Original/G14 acceptance history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedOriginalReceipt {
    pub execution_context: Hash64,
    pub subject: Hash64,
    pub original_block: Hash64,
    pub g14_block: Hash64,
    pub g14_approval: Hash64,
}

fn check_selected_original(
    receipt: Option<SelectedOriginalReceipt>,
    history: GateCHistory,
    execution_context: Hash64,
    subject: &CertificationSubject,
    frozen_subject: Hash64,
    g14_approval: Hash64,
) -> io::Result<()> {
    let subject_id = subject.subject_id().map_err(|_| invalid("invalid GC2 Original subject encoding"))?;
    let expected = SelectedOriginalReceipt {
        execution_context,
        subject: subject_id,
        original_block: history.original,
        g14_block: history.g14,
        g14_approval,
    };
    if frozen_subject != subject_id || receipt != Some(expected) {
        return Err(invalid("GC2 freeze lacks the matching selected Original and G14 receipt"));
    }
    Ok(())
}

/// The result of checking the dedicated freeze and the signed, reconstructible
/// TB1 certificate on its selected history. No caller supplies its seed bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedGateCRelease {
    frozen_selection: Hash64,
    source: SeedMaterial,
    first_share_position: u64,
    certificate: Hash64,
    seed: [u8; 32],
}

impl VerifiedGateCRelease {
    pub fn frozen_selection(&self) -> Hash64 {
        self.frozen_selection
    }

    pub fn source(&self) -> SeedMaterial {
        self.source
    }

    pub fn first_share_position(&self) -> u64 {
        self.first_share_position
    }

    pub fn certificate(&self) -> Hash64 {
        self.certificate
    }

    pub fn seed(&self) -> [u8; 32] {
        self.seed
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        frozen_selection: Hash64,
        source: SeedMaterial,
        first_share_position: u64,
        certificate: Hash64,
        seed: [u8; 32],
    ) -> Self {
        Self { frozen_selection, source, first_share_position, certificate, seed }
    }
}

pub struct GateCPublication<'a> {
    protocol_profile: Hash64,
    gate: BranchPublicationGate,
    qualified: &'a Tb1Qualification<'a>,
    source: SeedMaterial,
    frozen_selection: Hash64,
    first_share_position: u64,
}

impl<'a> GateCPublication<'a> {
    /// The owner supplies the GC2-authorized round and openings of the
    /// accepted Original, G14 result and prospective freeze consent.
    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        native: &dyn ConsensusApi,
        profile: crate::palw_gc2::profile::Gc2Profile,
        round: &GateCRound,
        work: &WorkContext,
        subject: &CertificationSubject,
        selection: &FrozenSelection,
        policy: &DrawPolicy,
        history: GateCHistory,
        close: Hash64,
        qualified: &'a Tb1Qualification<'a>,
        consent_block: Hash64,
        consent: &VerifiedFreezeConsent,
    ) -> io::Result<Self> {
        Self::observe_contract(
            native,
            profile,
            round,
            work,
            subject,
            selection,
            policy,
            history,
            close,
            qualified,
            consent_block,
            consent,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn observe_funded(
        native: &dyn ConsensusApi,
        context: &crate::palw_state_v2::gc2_dealer_publication::Gc2DealerContext,
        work: &WorkContext,
        subject: &CertificationSubject,
        selection: &FrozenSelection,
        policy: &DrawPolicy,
        history: GateCHistory,
        close: Hash64,
        qualified: &'a Tb1Qualification<'a>,
        consent_block: Hash64,
        consent: &VerifiedFreezeConsent,
    ) -> io::Result<Self> {
        Self::observe_contract(
            native,
            context.profile(),
            &context.grant().round,
            work,
            subject,
            selection,
            policy,
            history,
            close,
            qualified,
            consent_block,
            consent,
            context.event_calendar(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn observe_contract(
        native: &dyn ConsensusApi,
        profile: crate::palw_gc2::profile::Gc2Profile,
        round: &GateCRound,
        work: &WorkContext,
        subject: &CertificationSubject,
        selection: &FrozenSelection,
        policy: &DrawPolicy,
        history: GateCHistory,
        close: Hash64,
        qualified: &'a Tb1Qualification<'a>,
        consent_block: Hash64,
        consent: &VerifiedFreezeConsent,
        event_calendar: bool,
    ) -> io::Result<Self> {
        round.check_protocol_scope(profile, work)?;
        let source = round.prepared_source(qualified)?;
        let frozen_selection = selection.selection_id().map_err(|_| invalid("invalid GC2 frozen selection encoding"))?;
        let execution_context = work.execution_context_id().map_err(|_| invalid("invalid GC2 execution context"))?;
        if selection.execution_context_id != execution_context
            || selection.resources_and_cost != policy.resources_and_cost
            || selection.g14_approval == Hash64::default()
            || selection.selection_rule != policy.selection_rule().map_err(|_| invalid("invalid GC2 policy encoding"))?
            || source != policy.gate_c
            || [policy.exec, policy.g14_panel].into_iter().any(|prior| {
                prior.session == Hash64::default()
                    || prior.material == Hash64::default()
                    || prior.session == source.session
                    || prior.material == source.material
            })
        {
            return Err(invalid("GC2 TB1 freeze differs from the original scope or reuses its release source"));
        }

        let get_header = |hash| native.get_header(hash).map_err(Error::other);
        let header = get_header(close)?;
        let stable_block = consent_block;
        let stable = get_header(stable_block)?;
        let closed_at = round.freeze_position_for_contract(header.daa_score, header.blue_score, event_calendar)?;
        let stable_at = position(stable.daa_score, stable.blue_score, 3)?;
        if !profile.active_at(header.daa_score)
            || !profile.active_at(stable.daa_score)
            || header.daa_score >= round.release_from_daa
            || stable.daa_score >= round.release_from_daa
            || stable_at <= closed_at
            || policy.freeze_position != closed_at
        {
            return Err(invalid("GC2 TB1 close or observation lies outside its original schedule"));
        }
        if close == stable_block || !native.is_chain_ancestor_of(close, stable_block).map_err(Error::other)? {
            return Err(invalid("GC2 freeze consent is outside the original semantic history"));
        }
        let parent = native.get_selected_parent_hash(close).map_err(Error::other)?;
        let expected =
            FreezeConsentStatement::from_frozen(profile, round, work, subject, selection, policy, history, close, parent, qualified)?;
        if consent.statement() != &expected {
            return Err(invalid("GC2 freeze consent changes the authenticated native assignment"));
        }
        // The owner additionally authenticates the exact accepted certificate
        // body and the new-format funding receipt at consent_block. Signatures
        // fix only this assignment; they grant no chain-finality authority.

        // Read the accepted registration contract from the same history as the
        // freeze. An Original identifier or a G14 result from a prior contract
        // cannot authorize the first Gate C share.
        let receipt = native.palw_gc2_original_receipt(close, subject.original_id)?;
        check_selected_original(receipt, history, execution_context, subject, selection.subject_id, selection.g14_approval)?;
        let ancestor = |a, b| native.is_chain_ancestor_of(a, b).map_err(Error::other);
        if !ancestor(history.preparation, parent)?
            || !ancestor(work.execution_anchor, history.original)?
            || !ancestor(history.original, history.g14)?
            || !ancestor(history.g14, parent)?
        {
            return Err(invalid("GC2 TB1 preparation, Original or G14 is outside the selected close history"));
        }
        let chain = round.network.as_bytes();
        let prep = round.preparation_commitment(qualified)?;
        let freeze_id = round.freeze_commitment(qualified, selection, history, parent)?.as_bytes();
        if !native.palw_coinbase_commits_to(chain, history.preparation, prep.as_byte_slice()).map_err(Error::other)?
            || !native.palw_coinbase_commits_to(chain, close, &freeze_id).map_err(Error::other)?
        {
            return Err(invalid("GC2 TB1 branch does not commit to the preparation and freeze"));
        }
        let release_from_daa = if event_calendar { stable.daa_score } else { round.release_from_daa };
        let first_share_position =
            daa_start(release_from_daa)?.max(stable_at.checked_add(1).ok_or_else(|| invalid("GC2 TB1 release position overflow"))?);
        if first_share_position >= daa_start(round.deadline_exclusive_daa)? {
            return Err(invalid("GC2 TB1 freeze leaves no authorized release window"));
        }
        let gate = BranchPublicationGate {
            successor: None,
            close,
            chain,
            round: source.session.as_bytes(),
            panel_closure: None,
            qual_root: qualified.root(),
            freeze_id,
            release_from_daa,
            deadline_exclusive_daa: round.deadline_exclusive_daa,
            short_certificate: None,
            event_reservation: None,
            stable_block,
            closed_at,
            stable_at,
        };
        Ok(Self { protocol_profile: profile.id(), gate, qualified, source, frozen_selection, first_share_position })
    }

    pub fn protocol_profile(&self) -> Hash64 {
        self.protocol_profile
    }

    pub fn first_share_position(&self) -> u64 {
        self.first_share_position
    }

    pub fn qualification(&self) -> &Tb1Qualification<'_> {
        self.qualified
    }

    pub fn close(&self) -> Hash64 {
        self.gate.close
    }

    pub fn observation_block(&self) -> Hash64 {
        self.gate.stable_block
    }

    pub fn freeze_id(&self) -> [u8; 64] {
        self.gate.freeze_id
    }

    pub fn release_window(&self) -> std::ops::Range<u64> {
        self.gate.release_from_daa..self.gate.deadline_exclusive_daa
    }

    /// Authenticate and reconstruct a sponsor's complete release batch before signing.
    /// Source-block position and the coinbase commitment are checked by candidate_batch_marker.
    pub fn verify_sponsor_batch(&self, payload: &[u8], maximum_bytes: usize) -> io::Result<()> {
        use crate::palw_native_resource_v1::reserve_native_pending_requests_v1;
        use crate::palw_tb1::release_batch_carrier::{assemble_schedule_releases, decode_release_batch};
        if payload.len() > maximum_bytes {
            return Err(invalid("GC2 sponsor batch exceeds its signed envelope"));
        }
        let limits = PublicationLimits::for_native_batch(maximum_bytes, self.qualified)?;
        let bytes = payload
            .len()
            .checked_mul(8)
            .and_then(|n| n.checked_add(limits.matrix_cells.checked_mul(128)?))
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "GC2 sponsor workspace overflows"))?;
        let _owner = reserve_native_pending_requests_v1(bytes as u64)
            .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
        let rows = decode_release_batch(payload, 4, limits.message_bytes).map_err(|_| invalid("invalid GC2 sponsor batch"))?;
        if rows.len() < 3 {
            return Err(invalid("GC2 sponsor batch has no signed quorum"));
        }
        let mut packets: [Option<Vec<u8>>; 4] = Default::default();
        for retained in &rows {
            let row = retained.view();
            let seat = row.row.holder_slot;
            let entry = packets.get_mut(seat).filter(|entry| entry.is_none()).ok_or_else(|| invalid("duplicate GC2 release seat"))?;
            let mut message = super::super::signatures::release_message(&row.row, limits.message_bytes)
                .ok_or_else(|| invalid("invalid GC2 signed release message"))?;
            message.extend_from_slice(row.signature.as_slice());
            *entry = Some(message);
        }
        let checked = assemble_schedule_releases(
            self.qualified,
            Hash64::from_bytes(self.freeze_id()),
            &packets.each_ref().map(|p| p.as_deref()),
            limits,
        )
        .map_err(|_| invalid("GC2 release shares do not reconstruct"))?;
        if checked != payload {
            return Err(invalid("GC2 release changed its canonical signed quorum"));
        }
        Ok(())
    }
    /// Validate the actual, signed reconstruction batch before its ordinary
    /// paid carrier can consume one of this contract's original service units.
    pub fn candidate_batch_marker(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        candidate: &Block,
        limits: PublicationLimits,
    ) -> io::Result<[u8; 64]> {
        use crate::palw_native_resource_v1::reserve_native_pending_requests_v1;
        if !candidate.header.direct_parents().contains(&parent)
            || !native.is_chain_ancestor_of(self.gate.stable_block, parent).map_err(Error::other)?
        {
            return Err(invalid("GC2 release candidate leaves its original consent branch"));
        }
        self.gate.check_window(candidate.header.daa_score)?;
        let limits = PublicationLimits { records: limits.records.min(self.qualified.roster().coordinates.len()), ..limits };
        if limits.records < 3 || limits.records > 4 {
            return Err(invalid("GC2 release record bound differs from its original roster"));
        }
        let bytes = limits
            .message_bytes
            .checked_mul(limits.records)
            .and_then(|n| n.checked_add(limits.records * (SIGNATURE_BYTES + 1024)))
            .and_then(|n| n.checked_add(limits.matrix_cells.checked_mul(128)?))
            .ok_or_else(|| Error::new(ErrorKind::WouldBlock, "GC2 release workspace overflows"))?;
        let lease =
            reserve_native_pending_requests_v1(bytes as u64).map_err(|why| Error::new(ErrorKind::WouldBlock, why.to_string()))?;
        let retained = release_batch_from_block(candidate, limits.records, limits.message_bytes)
            .map_err(|_| invalid("invalid GC2 release batch encoding"))?;
        if retained.len() < 3 {
            return Err(invalid("GC2 release batch has no original 3-of-4 quorum"));
        }
        let rows: Vec<_> = retained.iter().map(|row| row.view()).collect();
        let context =
            Tb1ReleaseContext { round_ref: &self.gate.round, qual_root: self.gate.qual_root, freeze_id: self.gate.freeze_id };
        let mut prior = None;
        for signed in &rows {
            let row = signed.row;
            if row.context != context || prior.is_some_and(|old| old >= row.holder_slot) {
                return Err(invalid("GC2 release batch has duplicate or unordered original holders"));
            }
            prior = Some(row.holder_slot);
            let key = self
                .qualified
                .roster()
                .holder_keys
                .get(row.holder_slot)
                .ok_or_else(|| invalid("GC2 release holder is outside the funded roster"))?;
            let message = self
                .qualified
                .holder_release_message(&row, key, limits.message_bytes)
                .map_err(|_| invalid("GC2 release changes its prepared shares"))?;
            if !super::super::signatures::verify(key, signed.signature.as_slice(), &message, super::super::signatures::RELEASE_CONTEXT)
            {
                return Err(invalid("GC2 release signature differs from its original assignment"));
            }
        }
        let accepted_position = position(candidate.header.daa_score, candidate.header.blue_score, 2)?;
        let signed: BTreeMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| (index, Tb1SignedRelease { row: row.row, accepted_position, signature: row.signature.as_slice() }))
            .collect();
        let cut = self.gate.release_cut(context, &candidate.header)?;
        let set = Tb1ReleaseSet::new(&cut, self.qualified, &signed, limits.records, limits.message_bytes)
            .map_err(|_| invalid("GC2 release cut is outside the original window"))?;
        let certificate = set.assemble(limits.matrix_cells).map_err(|_| invalid("GC2 release batch does not reconstruct"))?;
        set.verify_seed(&certificate).map_err(|_| invalid("GC2 release reconstruction is inconsistent"))?;
        let marker = batch_commitment(&rows, limits)?;
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        Ok(marker)
    }

    /// Candidate computation uses the dedicated prospective consent. It cannot
    /// enter the legacy Finalized/short-certificate publication gate.
    pub fn candidate_certificate_marker(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        batch: Hash64,
        candidate: &Block,
        limits: PublicationLimits,
    ) -> io::Result<([u8; 64], Tb1BeaconSeed)> {
        if !candidate.header.direct_parents().contains(&parent)
            || batch == candidate.hash()
            || !native.is_chain_ancestor_of(batch, parent).map_err(Error::other)?
            || !native.is_chain_ancestor_of(self.gate.stable_block, parent).map_err(Error::other)?
        {
            return Err(invalid("GC2 certificate candidate leaves its original consent and batch history"));
        }
        with_published_batch(native, batch, limits, |rows| {
            self.gate.assemble_for_header(native, batch, &candidate.header, rows, self.qualified, limits)
        })
    }

    pub fn verify_candidate_release(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        batch: Hash64,
        candidate: &Block,
        limits: PublicationLimits,
    ) -> io::Result<VerifiedGateCRelease> {
        let (marker, seed) = self.candidate_certificate_marker(native, parent, batch, candidate, limits)?;
        if super::super::qf1_original_carrier::qf1_marker(candidate) != Some(marker) {
            return Err(invalid("GC2 certificate candidate lacks its exact native commitment"));
        }
        Ok(VerifiedGateCRelease {
            frozen_selection: self.frozen_selection,
            source: self.source,
            first_share_position: self.first_share_position,
            certificate: candidate.hash(),
            seed: *seed.as_bytes(),
        })
    }

    /// Reconstruct from the normal native, branch-pinned release batch and
    /// verify the certificate marker. The authorized window comes from the
    /// original freeze observation, never from the certificate timestamp.
    pub fn read_verified_release(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        batch: Hash64,
        certificate: Hash64,
        limits: PublicationLimits,
    ) -> io::Result<VerifiedGateCRelease> {
        if !native.is_chain_ancestor_of(self.gate.stable_block, parent).map_err(Error::other)? {
            return Err(invalid("GC2 release parent does not retain the consent history"));
        }
        let seed = with_published_batch(native, batch, limits, |rows| {
            let (marker, seed) = self.gate.assemble_on_branch(native, parent, batch, certificate, rows, self.qualified, limits)?;
            if certificate == batch || !native.palw_coinbase_commits_to(self.gate.chain, certificate, &marker).map_err(Error::other)? {
                return Err(invalid("GC2 release certificate differs from its native block"));
            }
            Ok(seed)
        })?;
        Ok(VerifiedGateCRelease {
            frozen_selection: self.frozen_selection,
            source: self.source,
            first_share_position: self.first_share_position,
            certificate,
            seed: *seed.as_bytes(),
        })
    }
}

fn commit(domain: &[u8], value: &impl BorshSerialize) -> io::Result<Hash64> {
    let encoded = borsh::to_vec(value)?;
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(encoded).finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        errors::consensus::{ConsensusError, ConsensusResult},
        palw_tb1::{Tb1Field, bootstrap::Tb1BootstrapPlan, qualification::Tb1Roster, releases::Tb1HolderRelease},
        tx::Transaction,
    };
    use libcrux_ml_dsa::ml_dsa_87;
    use std::sync::Arc;

    fn id(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }

    fn round() -> GateCRound {
        GateCRound {
            network: id(40),
            genesis: id(41),
            profile: id(42),
            authorization: id(43),
            slot: id(44),
            roster_root: id(45),
            close_blue_score: 1,
            release_from_daa: 3,
            deadline_exclusive_daa: 6,
        }
    }

    #[test]
    fn freeze_requires_the_selected_gc2_original_and_g14_for_this_subject() {
        let history = GateCHistory { preparation: id(1), original: id(2), g14: id(3) };
        let subject = CertificationSubject {
            attempt: id(4),
            work_key: id(5),
            original_id: id(6),
            roots: [id(7); 4],
            counts: [1, 2, 3, 4],
            ticket: [8; 32],
        };
        let receipt = SelectedOriginalReceipt {
            execution_context: id(9),
            subject: subject.subject_id().unwrap(),
            original_block: history.original,
            g14_block: history.g14,
            g14_approval: id(10),
        };
        let check = |row, s: &CertificationSubject| check_selected_original(row, history, id(9), s, receipt.subject, id(10));
        assert!(check(Some(receipt), &subject).is_ok());
        assert!(check(None, &subject).is_err());
        for wrong in [
            SelectedOriginalReceipt { execution_context: id(11), ..receipt },
            SelectedOriginalReceipt { original_block: id(11), ..receipt },
            SelectedOriginalReceipt { g14_block: id(11), ..receipt },
            SelectedOriginalReceipt { g14_approval: id(11), ..receipt },
        ] {
            assert!(check(Some(wrong), &subject).is_err());
        }
        for altered in [
            CertificationSubject { original_id: id(12), ..subject },
            CertificationSubject { roots: [id(12); 4], ..subject },
            CertificationSubject { counts: [10; 4], ..subject },
            CertificationSubject { ticket: [12; 32], ..subject },
        ] {
            assert!(check(Some(receipt), &altered).is_err());
        }
    }

    #[test]
    fn round_ref_is_separate_from_every_legacy_mining_purpose() {
        use crate::palw_tb1::freeze::{Tb1MiningPurpose, Tb1MiningRound};
        let gc2 = round();
        for purpose in [Tb1MiningPurpose::Exec, Tb1MiningPurpose::Panel, Tb1MiningPurpose::ModelAudit] {
            let legacy = Tb1MiningRound {
                chain_id: gc2.network.as_bytes(),
                roster_root: gc2.roster_root.as_bytes(),
                role_epoch: 2,
                logical_round: 3,
                purpose,
                schedule_id: gc2.authorization.as_bytes(),
                close_blue_score: gc2.close_blue_score,
                release_from_daa: gc2.release_from_daa,
                deadline_exclusive_daa: gc2.deadline_exclusive_daa,
            };
            assert_ne!(gc2.round_ref().unwrap().as_bytes(), legacy.id());
        }
        for changed in
            [GateCRound { slot: id(48), ..gc2 }, GateCRound { profile: id(48), ..gc2 }, GateCRound { genesis: id(48), ..gc2 }]
        {
            assert_ne!(gc2.round_ref().unwrap(), changed.round_ref().unwrap());
        }
    }

    struct History {
        blocks: BTreeMap<Hash64, Block>,
        markers: BTreeMap<Hash64, [u8; 64]>,
    }

    impl ConsensusApi for History {
        fn get_header(&self, hash: Hash64) -> ConsensusResult<Arc<Header>> {
            Ok(self.get_block(hash)?.header)
        }

        fn get_block(&self, hash: Hash64) -> ConsensusResult<Block> {
            self.blocks.get(&hash).cloned().ok_or(ConsensusError::MissingData(hash))
        }

        fn is_chain_ancestor_of(&self, ancestor: Hash64, mut tip: Hash64) -> ConsensusResult<bool> {
            while tip != ancestor && tip != id(0) {
                tip = self.get_header(tip)?.direct_parents()[0];
            }
            Ok(tip == ancestor)
        }

        fn palw_coinbase_commits_to(&self, domain: [u8; 64], hash: Hash64, marker: &[u8; 64]) -> ConsensusResult<bool> {
            Ok(domain == round().network.as_bytes() && self.markers.get(&hash) == Some(marker))
        }
    }

    fn block(n: u8, transactions: Vec<Transaction>) -> Block {
        let mut header = Header::from_precomputed_hash(id(n), vec![id(n - 1)]);
        header.blue_score = u64::from(n);
        header.daa_score = u64::from(n);
        Block::new(header, transactions)
    }

    fn field(value: u8) -> Tb1Field {
        let mut bytes = [0; 66];
        bytes[65] = value;
        Tb1Field::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn selected_release_reader_requires_real_signed_quorum_and_certificate_marker() {
        let keys = [1, 2, 3, 4].map(|n| ml_dsa_87::generate_key_pair([n; 32]));
        let public = keys.each_ref().map(|key| key.verification_key.clone());
        let coordinates = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &public, f: 1 };
        let round = GateCRound { roster_root: Hash64::from_bytes(roster.root().unwrap()), ..round() };
        let reference = round.round_ref().unwrap();
        let dealers = [0, 1, 2];
        let qualification = Tb1Qualification {
            round_ref: reference.as_byte_slice(),
            qual_root: id(51).as_bytes(),
            roster,
            preparation_deadline: 0,
            dealers: &dealers,
        };
        let source = round.prepared_source(&qualification).unwrap();
        let context =
            Tb1ReleaseContext { round_ref: reference.as_byte_slice(), qual_root: qualification.root(), freeze_id: id(52).as_bytes() };
        let limits = PublicationLimits { records: 4, message_bytes: 4096, matrix_cells: 4096 };
        let shares = coordinates.map(|x| dealers.map(|dealer| (dealer, field(2).mul_add(x, field(20 + dealer as u8)))));
        let rows: [_; 3] = std::array::from_fn(|holder_slot| Tb1HolderRelease { context, holder_slot, shares: &shares[holder_slot] });
        let signatures: [_; 3] = std::array::from_fn(|holder| {
            let msg = qualification.holder_release_message(&rows[holder], &public[holder], limits.message_bytes).unwrap();
            ml_dsa_87::sign(&keys[holder].signing_key, &msg, crate::palw_tb1::signatures::RELEASE_CONTEXT, [9; 32]).unwrap()
        });
        let published: [_; 3] = std::array::from_fn(|holder| PublishedRelease { row: rows[holder], signature: &signatures[holder] });
        let gate = BranchPublicationGate {
            successor: None,
            close: id(1),
            chain: round.network.as_bytes(),
            round: reference.as_bytes(),
            panel_closure: None,
            qual_root: context.qual_root,
            freeze_id: context.freeze_id,
            release_from_daa: 3,
            deadline_exclusive_daa: 6,
            short_certificate: None,
            event_reservation: None,
            stable_block: id(2),
            closed_at: position(1, 1, 3).unwrap(),
            stable_at: position(2, 2, 3).unwrap(),
        };
        let publication = GateCPublication {
            protocol_profile: id(99),
            gate,
            qualified: &qualification,
            source,
            frozen_selection: id(49),
            first_share_position: daa_start(3).unwrap(),
        };
        let batch = |rows: &[PublishedRelease<'_>]| {
            let payload = release_batch_payload(rows, limits).unwrap();
            let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
            (block(3, vec![tx]), batch_commitment(rows, limits).unwrap())
        };
        let (body, marker) = batch(&published);
        let cert = block(4, vec![]);
        let mut native = History {
            blocks: [(id(1), block(1, vec![])), (id(2), block(2, vec![])), (id(3), body), (id(4), cert.clone())].into(),
            markers: [(id(3), marker)].into(),
        };
        let (cert_marker, seed) =
            publication.gate.assemble_for_header(&native, id(3), &cert.header, &published, &qualification, limits).unwrap();
        assert_eq!(publication.candidate_batch_marker(&native, id(2), &native.blocks[&id(3)], limits).unwrap(), marker);
        let candidate = publication.candidate_certificate_marker(&native, id(3), id(3), &cert, limits).unwrap();
        assert_eq!(candidate.0, cert_marker);
        assert_eq!(candidate.1.as_bytes(), seed.as_bytes());
        // The mock has no finalized-state implementation. Native consent alone
        // is the prospective gate, while the exact actual marker is mandatory.
        assert!(publication.verify_candidate_release(&native, id(3), id(3), &cert, limits).is_err());
        let read = |native: &History| publication.read_verified_release(native, id(4), id(3), id(4), limits);
        assert!(read(&native).is_err());
        native.markers.insert(id(4), cert_marker);
        assert_eq!(read(&native).unwrap().seed(), *seed.as_bytes());

        let invalid: [_; 3] =
            std::array::from_fn(|holder| PublishedRelease { row: rows[holder], signature: &signatures[(holder + 1) % 3] });
        let (invalid_body, invalid_marker) = batch(&invalid);
        native.blocks.insert(id(3), invalid_body);
        native.markers.insert(id(3), invalid_marker);
        assert!(publication.candidate_batch_marker(&native, id(2), &native.blocks[&id(3)], limits).is_err());
        assert!(read(&native).is_err());
    }
    #[test]
    fn independent_dealer_scope_is_not_the_full_work_contract() {
        let h = Hash64::from_u64_word;
        let profile = crate::palw_gc2::profile::fixture_profile(h(42));
        let (mut work, _, _) = crate::palw_gc2::attestation::tests::verified_credit_fixture(h(1), 1, h(2), false);
        work.protocol_profile = profile.id();
        work.network_id = profile.manifest().network;
        work.genesis_hash = profile.manifest().genesis;
        let round = GateCRound {
            network: work.network_id,
            genesis: work.genesis_hash,
            profile: profile.dealer_id(),
            authorization: h(3),
            slot: h(4),
            roster_root: h(5),
            close_blue_score: 40,
            release_from_daa: 50,
            deadline_exclusive_daa: 70,
        };
        assert_ne!(profile.id(), profile.dealer_id());
        assert!(round.check_protocol_scope(profile, &work).is_ok());
        assert!(GateCRound { profile: profile.id(), ..round }.check_protocol_scope(profile, &work).is_err());
        work.protocol_profile = profile.dealer_id();
        assert!(round.check_protocol_scope(profile, &work).is_err());
        assert!(round.freeze_position(49, 40).is_ok());
        assert!(round.freeze_position(50, 40).is_err());
        assert!(round.freeze_position(49, 41).is_err());
        assert!(round.freeze_position(49, 39).is_err());
        assert_eq!(round.freeze_position_for_contract(49, 39, true).unwrap(), position(49, 39, 3).unwrap());
        assert!(round.freeze_position_for_contract(49, 41, true).is_err());
        assert!(round.freeze_position_for_contract(50, 39, true).is_err());
    }
}

crate::palw_native_resource_v1::native_struct!(GateCRound; network, genesis, profile, authorization, slot, roster_root, close_blue_score, release_from_daa, deadline_exclusive_daa);
