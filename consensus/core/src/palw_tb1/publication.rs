//! TB1 release verification from branch-pinned native history.
pub mod gc2;
pub mod gc2_conflict;
pub mod initial;

pub use crate::palw_tb1::release_batch_carrier::PublishedRelease;
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    header::Header,
    palw_native_settlement_v1::NativeSettlementSnapshotV1,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        freeze::{Tb1MiningClosure, Tb1MiningPurpose},
        panel_close::PanelCloseReceipt,
        qualification::{PreparedTb1Round, Tb1Qualification},
        release_batch_carrier::{SIGNATURE_BYTES, encode_release_batch, release_batch_from_block},
        releases::{Tb1BeaconCertificate, Tb1BeaconSeed, Tb1ReleaseContext, Tb1ReleaseCut, Tb1ReleaseSet, Tb1SignedRelease},
        signatures::release_message,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use sha3::{Digest, Sha3_512};
use std::{
    collections::BTreeMap,
    io::{self, Error, ErrorKind},
};

/// Release inputs restored from the accepted close and its branch-owned preparation.
pub struct SelectedHolderRound {
    pub closure: Tb1MiningClosure,
    pub prepared: PreparedTb1Round,
    pub message_limit: usize,
}

/// Bootstrap and common-duty rounds authenticate separate key authorities.
pub enum PreparedMiningRound {
    Bootstrap(PreparedTb1Round),
    Common { round: super::freeze::Tb1MiningRound, root: [u8; 64], dealers: Vec<usize> },
}

impl PreparedMiningRound {
    pub fn round(&self) -> super::freeze::Tb1MiningRound {
        match self {
            Self::Bootstrap(r) => r.round(),
            Self::Common { round, .. } => *round,
        }
    }

    pub fn root(&self) -> [u8; 64] {
        match self {
            Self::Bootstrap(r) => r.qualification().root(),
            Self::Common { root, .. } => *root,
        }
    }

    pub fn dealers(&self) -> &[usize] {
        match self {
            Self::Bootstrap(r) => r.dealers(),
            Self::Common { dealers, .. } => dealers,
        }
    }

    pub fn bootstrap(&self) -> io::Result<Tb1Qualification<'_>> {
        match self {
            Self::Bootstrap(r) => Ok(r.qualification()),
            Self::Common { .. } => Err(invalid("common duties require the selected common-duty ML-DSA-87 release keys")),
        }
    }

    pub fn limits(&self, max_mass: usize) -> io::Result<PublicationLimits> {
        match self {
            Self::Bootstrap(r) => PublicationLimits::for_native_batch(max_mass, &r.qualification()),
            Self::Common { dealers, .. } => {
                let records = (max_mass / super::release_batch_carrier::SIGNATURE_BYTES).min(4);
                let errors = records.checked_sub(3).ok_or_else(|| invalid("common quorum exceeds block capacity"))?;
                let matrix_cells = super::reconstruction::matrix_cells(1, errors, records)
                    .ok()
                    .and_then(|n| n.checked_mul(dealers.len()))
                    .ok_or_else(|| invalid("common release matrix exceeds capacity"))?;
                Ok(PublicationLimits { records, message_bytes: max_mass, matrix_cells })
            }
        }
    }
}

/// Inputs needed to sign a release, recovered from the accepted state at one parent.
pub struct SelectedHolderFreeze {
    pub close: Hash64,
    pub freeze_id: [u8; 64],
    pub prepared: PreparedMiningRound,
    pub message_limit: usize,
}

impl SelectedHolderFreeze {
    pub fn from_state(
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        parent: Hash64,
        close: Hash64,
        purpose: Tb1MiningPurpose,
        message_limit: usize,
    ) -> io::Result<Self> {
        let pending = || Error::new(ErrorKind::WouldBlock, "TB1 close or preparation unavailable at selected tip");
        let (preparation, marked_parent, freeze_id) = match purpose {
            Tb1MiningPurpose::Exec => {
                let row = state.tb1_exec_close_receipt(close).ok_or_else(pending)?;
                if row.block != close {
                    return Err(invalid("TB1 EXEC close identity mismatch"));
                }
                (row.preparation, row.selected_parent, row.freeze_id)
            }
            Tb1MiningPurpose::Panel => {
                let row = state.tb1_panel_close(close).ok_or_else(pending)?;
                let exec = state.tb1_exec_close_receipt(row.exec_close()).ok_or_else(pending)?;
                if row.block != close || exec.block != row.exec_close() {
                    return Err(invalid("TB1 PANEL close identity mismatch"));
                }
                (exec.preparation, row.parent, row.closure().commitment(row.parent))
            }
            Tb1MiningPurpose::ModelAudit => return Err(invalid("expected TB1 EXEC or PANEL holder round")),
        };
        let mut selected_edge = false;
        let prepared = if let Some(assignment) = state.tb1_common_preparation_assignment(preparation) {
            let pair = state.tb1_prepared_mining_pair(preparation, parent)?.ok_or_else(pending)?;
            let joint = state.tb1_common_joint_ready(assignment)?.ok_or_else(pending)?;
            let (round, root, index) = if purpose == Tb1MiningPurpose::Exec {
                (*pair.exec(), pair.exec_qual(), 0)
            } else {
                (*pair.panel(), pair.panel_qual(), 1)
            };
            selected_edge =
                state.tb1_common_prepared_epoch(preparation)?.is_some_and(|e| e.has_selected_joint() && joint.matches_common(&e));
            if round.schedule_id != assignment.as_bytes() || joint.plan != assignment || joint.block != preparation {
                return Err(invalid("common freeze and preparation name different assignments"));
            }
            PreparedMiningRound::Common {
                round,
                root,
                dealers: joint.rounds[index].qualified_ends().map(|(dealer, _)| dealer).collect(),
            }
        } else {
            let (exec, panel) = state.tb1_exec_panel_preparation(preparation, parent).ok_or_else(pending)?;
            PreparedMiningRound::Bootstrap(if purpose == Tb1MiningPurpose::Exec { exec } else { panel })
        };
        let round = prepared.round();
        let header = native.get_header(close).map_err(Error::other)?;
        // Only a retained EXEC or PANEL receipt verified under the selected-edge contract
        // can attest an overshot floor; a header on its own never can.
        if round.purpose != purpose
            || header.blue_score < round.close_blue_score
            || (!selected_edge && header.blue_score != round.close_blue_score)
            || header.daa_score >= round.release_from_daa
            || round.release_from_daa >= round.deadline_exclusive_daa
            || native.get_ghostdag_data(close).map_err(Error::other)?.selected_parent != marked_parent
            || !native.is_chain_ancestor_of(close, parent).map_err(Error::other)?
        {
            return Err(invalid("TB1 retained freeze differs from selected history"));
        }
        Ok(Self { close, freeze_id, prepared, message_limit })
    }
}

impl SelectedHolderRound {
    pub fn from_state(
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        tip: Hash64,
        close: Hash64,
        purpose: Tb1MiningPurpose,
        message_limit: usize,
    ) -> io::Result<Self> {
        let pending = || Error::new(ErrorKind::WouldBlock, "TB1 close or preparation unavailable at selected tip");
        let (prepared, closure, expected_freeze) = match purpose {
            Tb1MiningPurpose::Exec => {
                let receipt = state.tb1_exec_close_receipt(close).ok_or_else(pending)?;
                let (exec, _) = state.tb1_exec_panel_preparation(receipt.preparation, tip).ok_or_else(pending)?;
                let block = native.get_block(close).map_err(Error::other)?;
                if receipt.block != close || block.hash() != close {
                    return Err(invalid("TB1 EXEC close identity mismatch"));
                }
                let closure = ExecCloseCarrier::closure_from_block(&block, message_limit)
                    .map_err(|_| invalid("invalid TB1 EXEC close carrier"))?;
                (exec, closure, receipt.freeze_id)
            }
            Tb1MiningPurpose::Panel => {
                let receipt = state.tb1_panel_close(close).ok_or_else(pending)?;
                let exec = state.tb1_exec_close_receipt(receipt.exec_close()).ok_or_else(pending)?;
                if receipt.block != close || exec.block != receipt.exec_close() {
                    return Err(invalid("TB1 PANEL close identity mismatch"));
                }
                let (_, panel) = state.tb1_exec_panel_preparation(exec.preparation, tip).ok_or_else(pending)?;
                (panel, *receipt.closure(), receipt.closure().commitment(receipt.parent))
            }
            Tb1MiningPurpose::ModelAudit => return Err(invalid("expected TB1 EXEC or PANEL holder round")),
        };
        if closure.round.purpose != purpose
            || resolve_published_freeze(native, close, &closure, &prepared.qualification())? != expected_freeze
        {
            return Err(invalid("TB1 holder round differs from accepted close"));
        }
        Ok(Self { closure, prepared, message_limit })
    }
}

#[derive(Clone, Copy)]
pub struct PublicationLimits {
    pub records: usize,
    pub message_bytes: usize,
    pub matrix_cells: usize,
}

impl PublicationLimits {
    /// Bound reconstruction by the largest supporting set that the accepted
    /// roster and the block mass can carry.
    pub fn for_native_batch(max_block_mass: usize, q: &Tb1Qualification<'_>) -> io::Result<Self> {
        let records = max_block_mass / SIGNATURE_BYTES;
        let roster = q.roster();
        let support = records.min(roster.coordinates.len());
        let errors =
            support.checked_sub(roster.coordinates.len() - roster.f).ok_or_else(|| invalid("TB1 quorum exceeds block capacity"))?;
        let matrix_cells = super::reconstruction::matrix_cells(roster.f, errors, support)
            .ok()
            .and_then(|cells| cells.checked_mul(q.dealers.len()))
            .ok_or_else(|| invalid("TB1 release matrix exceeds native dimensions"))?;
        Ok(Self { records, message_bytes: max_block_mass, matrix_cells })
    }
}

pub const EXEC_CERTIFICATE_TAG: &[u8; 8] = b"TB1CRT01";
pub const PANEL_CERTIFICATE_TAG: &[u8; 8] = b"TB1PCF01";

/// Lookup data in an EXEC certificate candidate. Its coinbase carries the
/// existing certificate commitment. The release batch's selected parent is
/// the last pre-publication point at which to authenticate the freeze.
#[derive(Clone, Copy)]
pub struct ExecCertificateReference {
    pub close: Hash64,
    pub batch: Hash64,
}

impl ExecCertificateReference {
    pub fn encode(self) -> Vec<u8> {
        [EXEC_CERTIFICATE_TAG.as_slice(), self.close.as_byte_slice(), self.batch.as_byte_slice()].concat()
    }

    pub fn from_block(block: &Block) -> io::Result<Option<Self>> {
        read_certificate_reference(block, EXEC_CERTIFICATE_TAG).map(|row| row.map(|(close, batch)| Self { close, batch }))
    }
}

/// Lookup data for a certificate of a recorded PANEL close.
#[derive(Clone, Copy)]
pub struct PanelCertificateReference {
    pub close: Hash64,
    pub batch: Hash64,
}

impl PanelCertificateReference {
    pub fn encode(self) -> Vec<u8> {
        [PANEL_CERTIFICATE_TAG.as_slice(), self.close.as_byte_slice(), self.batch.as_byte_slice()].concat()
    }

    pub fn from_block(block: &Block) -> io::Result<Option<Self>> {
        read_certificate_reference(block, PANEL_CERTIFICATE_TAG).map(|row| row.map(|(close, batch)| Self { close, batch }))
    }
}

fn read_certificate_reference(block: &Block, tag: &[u8; 8]) -> io::Result<Option<(Hash64, Hash64)>> {
    let mut candidates =
        block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(tag));
    let Some(tx) = candidates.next() else { return Ok(None) };
    let bytes = &tx.payload[tag.len()..];
    let (close, batch) = bytes.split_first_chunk::<64>().ok_or_else(|| invalid("short TB1 certificate reference"))?;
    if candidates.next().is_some() {
        return Err(invalid("multiple TB1 certificate references"));
    }
    let batch = batch.try_into().map_err(|_| invalid("incorrect TB1 certificate reference length"))?;
    Ok(Some((Hash64::from_bytes(*close), Hash64::from_bytes(batch))))
}

fn count(n: usize) -> io::Result<[u8; 4]> {
    u32::try_from(n).map(u32::to_be_bytes).map_err(|_| invalid("TB1 count exceeds private encoding"))
}

pub fn batch_commitment(rows: &[PublishedRelease<'_>], limits: PublicationLimits) -> io::Result<[u8; 64]> {
    batch_digest(rows, limits.records, limits.message_bytes)
}

// Commit the wire rows as supporting evidence. Authorizing a release and accepting
// a certificate both require their own branch, signature and quorum checks.
pub fn release_batch_template_marker(transactions: &[crate::tx::Transaction], max_bytes: usize) -> Option<[u8; 64]> {
    use super::release_batch_carrier::{TAG, decode_release_batch};
    let mut carriers =
        transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
    let payload = &carriers.next()?.payload;
    if payload.len() > max_bytes || carriers.next().is_some() {
        return None;
    }
    let max_records = max_bytes / SIGNATURE_BYTES;
    let records = decode_release_batch(payload, max_records, max_bytes).ok()?;
    let rows: Vec<_> = records.iter().map(|record| record.view()).collect();
    batch_digest(&rows, max_records, max_bytes).ok()
}

fn batch_digest(rows: &[PublishedRelease<'_>], max_records: usize, max_message_bytes: usize) -> io::Result<[u8; 64]> {
    if rows.is_empty() || rows.len() > max_records {
        return Err(invalid("TB1 release batch size"));
    }
    let mut h = Sha3_512::new().chain_update(b"MISAKA/private/TB1/signed-batch/v1").chain_update(count(rows.len())?);
    for signed in rows {
        let msg = release_message(&signed.row, max_message_bytes).ok_or_else(|| invalid("TB1 release message exceeds bounds"))?;
        h.update(count(msg.len())?);
        h.update(msg);
        h.update(signed.signature.as_slice());
    }
    Ok(h.finalize().into())
}

pub fn release_batch_payload(rows: &[PublishedRelease<'_>], limits: PublicationLimits) -> io::Result<Vec<u8>> {
    encode_release_batch(rows, limits.records, limits.message_bytes)
        .map_err(|error| Error::new(ErrorKind::InvalidData, format!("TB1 release batch carrier: {error:?}")))
}

pub fn with_published_batch<T>(
    native: &dyn ConsensusApi,
    batch: Hash64,
    limits: PublicationLimits,
    read: impl FnOnce(&[PublishedRelease<'_>]) -> io::Result<T>,
) -> io::Result<T> {
    let block = native.get_block(batch).map_err(Error::other)?;
    if block.hash() != batch {
        return Err(invalid("TB1 release batch block hash differs"));
    }
    let records = release_batch_from_block(&block, limits.records, limits.message_bytes)
        .map_err(|error| Error::new(ErrorKind::InvalidData, format!("TB1 release batch carrier: {error:?}")))?;
    let rows: Vec<_> = records.iter().map(|record| record.view()).collect();
    read(&rows)
}

pub(crate) fn certificate_commitment(batch: Hash64, cert: &Tb1BeaconCertificate<'_, usize>) -> io::Result<[u8; 64]> {
    let mut h = Sha3_512::new()
        .chain_update(b"MISAKA/private/TB1/batch-certificate/v1")
        .chain_update(batch.as_bytes())
        .chain_update(count(cert.context.round_ref.len())?)
        .chain_update(cert.context.round_ref)
        .chain_update(cert.context.qual_root)
        .chain_update(cert.context.freeze_id)
        .chain_update(count(cert.dealers.len())?);
    for dealer in &cert.dealers {
        h.update(count(dealer.dealer_slot)?);
        h.update(count(dealer.coefficients.len())?);
        for c in &dealer.coefficients {
            h.update(c.to_bytes());
        }
        h.update(count(dealer.supporting_releases.len())?);
        for &ordinal in &dealer.supporting_releases {
            h.update(count(ordinal)?);
        }
    }
    Ok(h.finalize().into())
}

// Private order key: DAA first, selected-chain blue score second, intra-block
// phase last. This preserves ordering when many accepted blocks share one DAA.
// Limit checks prevent truncating a schedule or mapping distinct positions together.
pub(super) fn daa_start(daa: u64) -> io::Result<u64> {
    Ok(u64::from(u32::try_from(daa).map_err(|_| invalid("TB1 private DAA position overflow"))?) << 32)
}

pub(super) fn position(daa: u64, score: u64, phase: u32) -> io::Result<u64> {
    let low = u32::try_from(score).ok().and_then(|v| v.checked_mul(4)).ok_or_else(|| invalid("TB1 private blue position overflow"))?;
    Ok(daa_start(daa)? | u64::from(low + phase))
}

struct SuccessorPublication {
    source: super::common_role::RoleSource,
    ready: super::vss_public::successor_ready::JointReadyReceipt,
    purpose: super::rebootstrap::RecoveryPurpose,
}

/// Evidence at a selected-chain cut. The native owner resolves the mode from
/// the original assignment and its signed capacity policy.
pub enum PublicationView {
    Finalized(NativeSettlementSnapshotV1),
    Short { point: Hash64, certificate: Hash64 },
}

impl PublicationView {
    fn point(&self) -> Hash64 {
        match self {
            Self::Finalized(snapshot) => snapshot.generation,
            Self::Short { point, .. } => *point,
        }
    }

    fn certificate(&self) -> Option<Hash64> {
        match self {
            Self::Finalized(_) => None,
            Self::Short { certificate, .. } => Some(*certificate),
        }
    }

    pub fn check(&self, native: &dyn ConsensusApi, close: Hash64, parent: Hash64) -> io::Result<()> {
        match self {
            Self::Finalized(snapshot) => BranchPublicationGate::check_finalized_branch(native, close, parent, snapshot),
            Self::Short { point, certificate } => {
                if *point != parent
                    || *certificate == close
                    || !native.is_chain_ancestor_of(close, *certificate).map_err(Error::other)?
                    || (*certificate != parent && !native.is_chain_ancestor_of(*certificate, parent).map_err(Error::other)?)
                {
                    return Err(invalid("TB1 short freeze certificate is outside the selected publication history"));
                }
                Ok(())
            }
        }
    }
}

pub struct BranchPublicationGate {
    successor: Option<Box<SuccessorPublication>>,
    close: Hash64,
    chain: [u8; 64],
    round: [u8; 64],
    panel_closure: Option<Tb1MiningClosure>,
    qual_root: [u8; 64],
    freeze_id: [u8; 64],
    release_from_daa: u64,
    deadline_exclusive_daa: u64,
    short_certificate: Option<Hash64>,
    event_reservation: Option<super::stage_capacity::Reservation>,
    stable_block: Hash64,
    closed_at: u64,
    stable_at: u64,
}

/// Result of verifying the candidate's own certificate commitment against
/// the original branch-owned observation and qualification.
pub struct VerifiedTb1Publication {
    certificate: Hash64,
    close: Hash64,
    panel_closure: Option<Tb1MiningClosure>,
    freeze_id: [u8; 64],
    seed: Tb1BeaconSeed,
}

/// The EXEC certificate accepted for an already recorded native close.
#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct ExecCertificateReceipt {
    pub(crate) certificate: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) close: Hash64,
    pub(crate) freeze_id: [u8; 64],
    pub seed: [u8; 32],
}

impl ExecCertificateReceipt {
    pub fn certificate(&self) -> Hash64 {
        self.certificate
    }

    pub fn beacon_seed(&self) -> Tb1BeaconSeed {
        Tb1BeaconSeed::from_retained(self.seed)
    }
}

/// Verify the candidate against the selected parent's recorded EXEC close and
/// preparation. Both settlement views must be validated by the native owner.
#[allow(clippy::too_many_arguments)]
pub fn verify_prepared_exec_certificate(
    native: &dyn ConsensusApi,
    parent: Hash64,
    parent_state: &PalwChainStateV2,
    close: Hash64,
    close_limit: usize,
    observation: &PublicationView,
    settlement: &PublicationView,
    batch: Hash64,
    candidate: &Block,
    limits: PublicationLimits,
) -> io::Result<ExecCertificateReceipt> {
    let (gate, prepared) = BranchPublicationGate::observe_retained(
        native,
        parent_state,
        parent,
        close,
        Tb1MiningPurpose::Exec,
        close_limit,
        observation,
    )?;
    let marker = BranchPublicationGate::certificate_marker(candidate)?;
    let derived = gate.candidate_for_prepared(native, parent, settlement, batch, candidate, &prepared, limits)?;
    let publication = gate.publication_from_marker(candidate, marker, derived)?;
    Ok(ExecCertificateReceipt {
        certificate: publication.certificate,
        parent,
        close,
        freeze_id: publication.freeze_id,
        seed: *publication.seed.as_bytes(),
    })
}

/// Independent publication of the seed for one recorded PANEL freeze.
#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct PanelCertificateReceipt {
    pub(crate) certificate: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) close: Hash64,
    pub(crate) freeze_id: [u8; 64],
    pub seed: [u8; 32],
}

impl PanelCertificateReceipt {
    pub fn certificate(&self) -> Hash64 {
        self.certificate
    }
}

#[allow(clippy::too_many_arguments)]
pub fn verify_prepared_panel_certificate(
    native: &dyn ConsensusApi,
    parent: Hash64,
    close: &PanelCloseReceipt,
    q: &Tb1Qualification<'_>,
    observation: &NativeSettlementSnapshotV1,
    settlement: &NativeSettlementSnapshotV1,
    batch: Hash64,
    candidate: &Block,
    limits: PublicationLimits,
) -> io::Result<PanelCertificateReceipt> {
    let closure = close.closure();
    if closure.round.purpose != Tb1MiningPurpose::Panel {
        return Err(invalid("native PANEL receipt names another round purpose"));
    }
    let gate = BranchPublicationGate::observe(native, close.block, closure, q, observation)?;
    let freeze_id = closure.commitment(close.parent);
    if gate.freeze_id != freeze_id {
        return Err(invalid("TB1 certificate differs from the recorded PANEL freeze"));
    }
    let publication = gate.verify_published_candidate(native, parent, settlement, batch, candidate, q, limits)?;
    Ok(PanelCertificateReceipt {
        certificate: publication.certificate,
        parent,
        close: close.block,
        freeze_id,
        seed: *publication.seed.as_bytes(),
    })
}

/// Validate a PANEL certificate from the selected parent's accepted close and qualification.
#[allow(clippy::too_many_arguments)]
pub fn verify_retained_panel_certificate(
    native: &dyn ConsensusApi,
    parent: Hash64,
    state: &PalwChainStateV2,
    close: Hash64,
    close_limit: usize,
    observation: &PublicationView,
    settlement: &PublicationView,
    batch: Hash64,
    candidate: &Block,
    limits: PublicationLimits,
) -> io::Result<PanelCertificateReceipt> {
    let (gate, prepared) =
        BranchPublicationGate::observe_retained(native, state, parent, close, Tb1MiningPurpose::Panel, close_limit, observation)?;
    let marker = BranchPublicationGate::certificate_marker(candidate)?;
    let derived = gate.candidate_for_prepared(native, parent, settlement, batch, candidate, &prepared, limits)?;
    let publication = gate.publication_from_marker(candidate, marker, derived)?;
    Ok(PanelCertificateReceipt {
        certificate: publication.certificate,
        parent,
        close,
        freeze_id: publication.freeze_id,
        seed: *publication.seed.as_bytes(),
    })
}

impl VerifiedTb1Publication {
    pub fn seed(&self) -> Tb1BeaconSeed {
        self.seed
    }

    pub(super) fn panel_seed(
        &self,
        close: Hash64,
        closure: &Tb1MiningClosure,
        freeze_id: [u8; 64],
    ) -> io::Result<(Hash64, Tb1BeaconSeed)> {
        let Some(verified) = self.panel_closure else {
            return Err(invalid("expected a PANEL certificate"));
        };
        if self.close != close
            || verified.round.id() != closure.round.id()
            || verified.qual_root != closure.qual_root
            || verified.consumer_set_root != closure.consumer_set_root
            || verified.policy_root != closure.policy_root
            || self.freeze_id != freeze_id
        {
            return Err(invalid("TB1 certificate belongs to another PANEL freeze"));
        }
        Ok((self.certificate, self.seed))
    }
}

impl BranchPublicationGate {
    /// The owner supplies its validated settlement snapshot at the original
    /// pre-publication observation. A later snapshot cannot move this cut.
    pub fn observe(
        native: &dyn ConsensusApi,
        close: Hash64,
        closure: &Tb1MiningClosure,
        qualified: &Tb1Qualification<'_>,
        settlement: &NativeSettlementSnapshotV1,
    ) -> io::Result<Self> {
        let freeze_id = resolve_published_freeze(native, close, closure, qualified)?;
        Self::observe_freeze(
            native,
            close,
            &closure.round,
            qualified.root(),
            freeze_id,
            (closure.round.purpose == Tb1MiningPurpose::Panel).then_some(*closure),
            &PublicationView::Finalized(settlement.clone()),
        )
    }

    /// Resolve the freeze from the accepted branch state before applying the original finality and timing checks.
    pub fn observe_retained(
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        parent: Hash64,
        close: Hash64,
        purpose: Tb1MiningPurpose,
        close_limit: usize,
        settlement: &PublicationView,
    ) -> io::Result<(Self, PreparedMiningRound)> {
        let selected = SelectedHolderFreeze::from_state(native, state, parent, close, purpose, close_limit)?;
        let panel = if purpose == Tb1MiningPurpose::Panel {
            let receipt = state.tb1_panel_close(close).ok_or_else(|| invalid("missing native PANEL close"))?;
            let closure = *receipt.closure();
            if closure.round.id() != selected.prepared.round().id() || closure.qual_root != selected.prepared.root() {
                return Err(invalid("TB1 PANEL close differs from its retained qualification"));
            }
            Some(closure)
        } else {
            None
        };
        let mut gate = Self::observe_freeze(
            native,
            close,
            &selected.prepared.round(),
            selected.prepared.root(),
            selected.freeze_id,
            panel,
            settlement,
        )?;
        let round = selected.prepared.round();
        if let Some(source) = super::common_role::RoleSource::for_schedule(state, Hash64::from_bytes(round.schedule_id))? {
            use super::rebootstrap::RecoveryPurpose;
            let purpose = match purpose {
                Tb1MiningPurpose::Exec => RecoveryPurpose::Exec,
                Tb1MiningPurpose::Panel => RecoveryPurpose::Panel,
                Tb1MiningPurpose::ModelAudit => return Err(invalid("expected a recovered mining round")),
            };
            let ready = source.joint_ready(state)?.ok_or_else(|| invalid("successor freeze lacks joint Ready"))?;
            let i = purpose.ordinal() as usize;
            let schedule = &source.plan().rounds[i];
            if round.roster_root != source.plan().roster.as_bytes()
                || round.role_epoch != source.epoch_number()
                || round.logical_round != purpose.ordinal()
                || round.close_blue_score != schedule.vss_and_freeze_blue[5]
                || round.release_from_daa != schedule.release_from_daa
                || round.deadline_exclusive_daa != schedule.deadline_exclusive_daa
                || !ready.rounds[i].qualified_ends().map(|(dealer, _)| dealer).eq(selected.prepared.dealers().iter().copied())
                || !native.is_chain_ancestor_of(ready.block, close).map_err(Error::other)?
            {
                return Err(invalid("retained freeze differs from the authorized successor qualification"));
            }
            if let super::common_role::RoleSource::Common(epoch) = &source {
                let pair = super::qualification::QualifiedExecPanel::from_common_ready(state, epoch, &ready)?;
                let (expected, root) = match purpose {
                    RecoveryPurpose::Exec => (pair.exec(), pair.exec_qual()),
                    RecoveryPurpose::Panel => (pair.panel(), pair.panel_qual()),
                    RecoveryPurpose::Role => return Err(invalid("unexpected ROLE mining close")),
                };
                if round.id() != expected.id() || selected.prepared.root() != root {
                    return Err(invalid("mining freeze differs from the reserved common Ready qualification"));
                }
            }
            if state.tb1_event_service(source.plan_id())? {
                if gate.short_certificate.is_none() {
                    return Err(invalid("event release requires the selected short freeze certificate"));
                }
                gate.event_reservation = Some(
                    state
                        .tb1_stage_reservation(source.plan_id())?
                        .ok_or_else(|| invalid("event release lacks its signed allocation"))?,
                );
            }
            gate.successor = Some(Box::new(SuccessorPublication { source, ready, purpose }));
        }
        if let Some(certificate) = gate.short_certificate {
            let successor = gate.successor.as_ref().ok_or_else(|| invalid("short freeze lacks a successor assignment"))?;
            if !matches!(&successor.source, super::common_role::RoleSource::Common(_))
                || state.tb1_short_freeze(successor.source.round_for(successor.purpose))?
                    != Some([certificate, close, Hash64::from_bytes(selected.freeze_id)])
            {
                return Err(invalid("short freeze differs from the selected assignment receipt"));
            }
        }
        Ok((gate, selected.prepared))
    }

    fn observe_freeze(
        native: &dyn ConsensusApi,
        close: Hash64,
        round: &super::freeze::Tb1MiningRound,
        qual_root: [u8; 64],
        freeze_id: [u8; 64],
        panel_closure: Option<Tb1MiningClosure>,
        settlement: &PublicationView,
    ) -> io::Result<Self> {
        let stable_block = settlement.point();
        settlement.check(native, close, stable_block)?;
        let header = native.get_header(close).map_err(Error::other)?;
        let stable = native.get_header(stable_block).map_err(Error::other)?;
        if stable.daa_score >= round.deadline_exclusive_daa {
            return Err(Error::new(ErrorKind::TimedOut, "TB1 original release deadline elapsed"));
        }
        Ok(Self {
            successor: None,
            close,
            chain: round.chain_id,
            round: round.id(),
            panel_closure,
            qual_root,
            freeze_id,
            release_from_daa: round.release_from_daa,
            deadline_exclusive_daa: round.deadline_exclusive_daa,
            short_certificate: settlement.certificate(),
            event_reservation: None,
            stable_block,
            closed_at: position(header.daa_score, header.blue_score, 3)?,
            stable_at: position(stable.daa_score, stable.blue_score, 3)?,
        })
    }

    // This is the original common round only. An initial resident lease
    // authorizes separate fast_vss rounds, never early access to this seed.
    fn check_window(&self, daa: u64) -> io::Result<()> {
        if daa >= self.deadline_exclusive_daa {
            return Err(Error::new(ErrorKind::TimedOut, "TB1 original release deadline elapsed"));
        }
        if self.event_reservation.is_none() && daa < self.release_from_daa {
            return Err(invalid("native tip outside original TB1 release window"));
        }
        Ok(())
    }

    fn check_finalized_branch(
        native: &dyn ConsensusApi,
        close: Hash64,
        parent: Hash64,
        settlement: &NativeSettlementSnapshotV1,
    ) -> io::Result<()> {
        let finalized = settlement.finalized.ok_or_else(|| invalid("TB1 candidate parent has no finalized head"))?;
        if settlement.version != 1
            || settlement.generation != parent
            || !native.is_chain_ancestor_of(finalized, parent).map_err(Error::other)?
            || !native.is_chain_ancestor_of(close, finalized).map_err(Error::other)?
        {
            return Err(invalid("TB1 freeze outside the candidate parent's finalized history"));
        }
        Ok(())
    }

    pub fn assemble_on_branch(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        batch: Hash64,
        at: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<([u8; 64], Tb1BeaconSeed)> {
        if !native.is_chain_ancestor_of(batch, at).map_err(Error::other)?
            || !native.is_chain_ancestor_of(at, parent).map_err(Error::other)?
        {
            return Err(invalid("TB1 publication outside stabilized selected history"));
        }
        let header = native.get_header(at).map_err(Error::other)?;
        if let Some(successor) = &self.successor {
            return self.successor_for_header(native, batch, &header, successor, limits);
        }
        self.assemble_for_header(native, batch, &header, rows, q, limits)
    }

    fn assemble_for_header(
        &self,
        native: &dyn ConsensusApi,
        batch: Hash64,
        header: &Header,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<([u8; 64], Tb1BeaconSeed)> {
        if batch == self.stable_block || !native.is_chain_ancestor_of(self.stable_block, batch).map_err(Error::other)? {
            return Err(invalid("TB1 publication outside stabilized selected history"));
        }
        let digest = batch_commitment(rows, limits)?;
        if !native.palw_coinbase_commits_to(self.chain, batch, &digest).map_err(Error::other)? {
            return Err(invalid("TB1 release batch differs from native commitment"));
        }
        let publication = native.get_header(batch).map_err(Error::other)?;
        self.check_window(publication.daa_score)?;
        let accepted_position = position(publication.daa_score, publication.blue_score, 2)?;
        let context = Tb1ReleaseContext { round_ref: &self.round, qual_root: self.qual_root, freeze_id: self.freeze_id };
        let signed: BTreeMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| (i, Tb1SignedRelease { row: r.row, accepted_position, signature: r.signature.as_slice() }))
            .collect();
        self.check_window(header.daa_score)?;
        let cut = self.release_cut(context, header)?;
        let set = Tb1ReleaseSet::new(&cut, q, &signed, limits.records, limits.message_bytes)
            .map_err(|_| invalid("invalid TB1 release cut"))?;
        let cert = set.assemble(limits.matrix_cells).map_err(|_| invalid("TB1 batch lacks reconstructible quorum"))?;
        let seed = set.verify_seed(&cert).map_err(|_| invalid("TB1 certificate verification failed"))?;
        let marker = certificate_commitment(batch, &cert)?;
        Ok((marker, seed))
    }

    fn successor_for_header(
        &self,
        native: &dyn ConsensusApi,
        batch: Hash64,
        header: &Header,
        successor: &SuccessorPublication,
        limits: PublicationLimits,
    ) -> io::Result<([u8; 64], Tb1BeaconSeed)> {
        if batch == self.stable_block || !native.is_chain_ancestor_of(self.stable_block, batch).map_err(Error::other)? {
            return Err(invalid("successor batch precedes stable freeze"));
        }
        let block = native.get_block(batch).map_err(Error::other)?;
        if block.hash() != batch {
            return Err(invalid("successor release batch block hash differs"));
        }
        self.check_window(block.header.daa_score)?;
        self.check_window(header.daa_score)?;
        if let Some(reservation) = &self.event_reservation {
            use super::split_windows::Service;
            if !super::release_batch_carrier::event_release_source_permits(
                native,
                &block.header,
                successor.source.plan_id(),
                successor.purpose,
                self.close,
            )? || !reservation.event_permits(successor.purpose, Service::Release, block.header.blue_score, block.header.daa_score)
                || !reservation.event_permits(successor.purpose, Service::Certificate, header.blue_score, header.daa_score)
            {
                return Err(invalid("successor publication differs from its signed event allocation"));
            }
        }
        let round_ref = successor.source.round_for(successor.purpose);
        let context = Tb1ReleaseContext { round_ref: round_ref.as_byte_slice(), qual_root: self.qual_root, freeze_id: self.freeze_id };
        let cut = self.release_cut(context, header)?;
        super::release_batch_carrier::successor_certificate_from_batch(
            &block,
            &successor.source,
            &successor.ready,
            successor.purpose,
            &cut,
            limits,
        )
    }

    fn release_cut<'a>(&self, context: Tb1ReleaseContext<'a>, header: &Header) -> io::Result<Tb1ReleaseCut<'a>> {
        let after_stability = self.stable_at.checked_add(1).ok_or_else(|| invalid("TB1 gate overflow"))?;
        let release_from = match self.event_reservation {
            Some(_) => after_stability,
            None => daa_start(self.release_from_daa)?.max(after_stability),
        };
        Ok(Tb1ReleaseCut {
            context,
            closed_at: self.closed_at,
            stable_at: self.stable_at,
            release_from,
            deadline_exclusive: daa_start(self.deadline_exclusive_daa)?,
            certificate_at: position(header.daa_score, header.blue_score, 3)?,
        })
    }

    /// Compute the commitment a miner can insert before sealing the candidate.
    pub fn candidate_commitment(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &NativeSettlementSnapshotV1,
        batch: Hash64,
        candidate: &Block,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<([u8; 64], Tb1BeaconSeed)> {
        self.candidate_with_keys(native, parent, &PublicationView::Finalized(settlement.clone()), batch, candidate, Some(q), limits)
    }

    pub fn candidate_for_prepared(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &PublicationView,
        batch: Hash64,
        candidate: &Block,
        prepared: &PreparedMiningRound,
        limits: PublicationLimits,
    ) -> io::Result<([u8; 64], Tb1BeaconSeed)> {
        let bootstrap = match prepared {
            PreparedMiningRound::Bootstrap(round) => Some(round.qualification()),
            PreparedMiningRound::Common { .. } => {
                if !self.successor.as_ref().is_some_and(|p| matches!(&p.source, super::common_role::RoleSource::Common(_))) {
                    return Err(invalid("common release has no selected common signer roster"));
                }
                None
            }
        };
        self.candidate_with_keys(native, parent, settlement, batch, candidate, bootstrap.as_ref(), limits)
    }

    fn candidate_with_keys(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &PublicationView,
        batch: Hash64,
        candidate: &Block,
        q: Option<&Tb1Qualification<'_>>,
        limits: PublicationLimits,
    ) -> io::Result<([u8; 64], Tb1BeaconSeed)> {
        if settlement.certificate() != self.short_certificate {
            return Err(invalid("TB1 publication views disagree on the freeze authority"));
        }
        settlement.check(native, self.close, parent)?;
        if batch == candidate.hash() || !native.is_chain_ancestor_of(batch, parent).map_err(Error::other)? {
            return Err(invalid("TB1 release batch does not precede the candidate"));
        }
        if let Some(successor) = &self.successor {
            return self.successor_for_header(native, batch, &candidate.header, successor, limits);
        }
        let q = q.ok_or_else(|| invalid("missing bootstrap release keys"))?;
        with_published_batch(native, batch, limits, |rows| self.assemble_for_header(native, batch, &candidate.header, rows, q, limits))
    }

    /// Resolve an in-flight certificate with its own header and coinbase.
    /// The native owner pins the candidate parent and its settlement snapshot.
    #[allow(clippy::too_many_arguments)]
    pub fn verify_published_candidate(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &NativeSettlementSnapshotV1,
        batch: Hash64,
        candidate: &Block,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<VerifiedTb1Publication> {
        let marker = Self::certificate_marker(candidate)?;
        let derived = self.candidate_commitment(native, parent, settlement, batch, candidate, q, limits)?;
        self.publication_from_marker(candidate, marker, derived)
    }

    fn certificate_marker(candidate: &Block) -> io::Result<[u8; 64]> {
        super::qf1_original_carrier::qf1_marker(candidate).ok_or_else(|| invalid("TB1 certificate candidate has no commitment"))
    }

    fn publication_from_marker(
        &self,
        candidate: &Block,
        marker: [u8; 64],
        (expected, seed): ([u8; 64], Tb1BeaconSeed),
    ) -> io::Result<VerifiedTb1Publication> {
        if marker != expected {
            return Err(invalid("TB1 certificate differs from candidate block"));
        }
        Ok(VerifiedTb1Publication {
            certificate: candidate.hash(),
            close: self.close,
            panel_closure: self.panel_closure,
            freeze_id: self.freeze_id,
            seed,
        })
    }

    /// Check a recorded release against the candidate's selected parent.
    /// The native owner supplies its validated settlement snapshot for that
    /// parent. The gate still binds the original pre-publication observation.
    #[allow(clippy::too_many_arguments)]
    pub fn read_seed_at_parent(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &NativeSettlementSnapshotV1,
        batch: Hash64,
        certificate: Hash64,
        rows: &[PublishedRelease<'_>],
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<Tb1BeaconSeed> {
        Self::check_finalized_branch(native, self.close, parent, settlement)?;
        let (marker, seed) = self.assemble_on_branch(native, parent, batch, certificate, rows, q, limits)?;
        if certificate == batch || !native.palw_coinbase_commits_to(self.chain, certificate, &marker).map_err(Error::other)? {
            return Err(invalid("TB1 certificate differs from selected block"));
        }
        Ok(seed)
    }

    /// Read the candidate branch's published rows without using the live tip.
    #[allow(clippy::too_many_arguments)]
    pub fn read_published_seed_at_parent(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        settlement: &NativeSettlementSnapshotV1,
        batch: Hash64,
        certificate: Hash64,
        q: &Tb1Qualification<'_>,
        limits: PublicationLimits,
    ) -> io::Result<Tb1BeaconSeed> {
        if self.successor.is_some() {
            // Successor rows must be read from the committed batch body.
            return self.read_seed_at_parent(native, parent, settlement, batch, certificate, &[], q, limits);
        }
        with_published_batch(native, batch, limits, |rows| {
            self.read_seed_at_parent(native, parent, settlement, batch, certificate, rows, q, limits)
        })
    }
}

fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

/// Bind the authenticated qualification to its actual close block.
pub fn resolve_published_freeze(
    native: &(impl ConsensusApi + ?Sized),
    accepting_block: Hash64,
    closure: &Tb1MiningClosure,
    qualified: &Tb1Qualification<'_>,
) -> io::Result<[u8; 64]> {
    let round = &closure.round;
    if qualified.round_ref() != round.id()
        || qualified.root() != closure.qual_root
        || qualified.roster().root().ok() != Some(round.roster_root)
    {
        return Err(invalid("TB1 closure differs from the prepared round"));
    }
    let header = native.get_header(accepting_block).map_err(Error::other)?;
    if header.blue_score != round.close_blue_score
        || header.daa_score >= round.release_from_daa
        || round.release_from_daa >= round.deadline_exclusive_daa
    {
        return Err(invalid("TB1 close block outside its original schedule"));
    }
    let parent = native.get_ghostdag_data(accepting_block).map_err(Error::other)?.selected_parent;
    let freeze_id = closure.commitment(parent);
    if !native.palw_coinbase_commits_to(round.chain_id, accepting_block, &freeze_id).map_err(Error::other)? {
        return Err(invalid("TB1 close block does not commit to the supplied closure"));
    }
    Ok(freeze_id)
}

#[cfg(test)]
mod short_publication_tests {
    use super::*;
    use crate::errors::consensus::{ConsensusError, ConsensusResult};

    struct SelectedParents(Vec<(Hash64, Hash64)>);

    impl ConsensusApi for SelectedParents {
        fn is_chain_ancestor_of(&self, ancestor: Hash64, mut block: Hash64) -> ConsensusResult<bool> {
            let genesis = Hash64::from_bytes([0; 64]);
            while block != ancestor && block != genesis {
                block = self.0.iter().find(|(child, _)| *child == block).ok_or(ConsensusError::MissingData(block))?.1;
            }
            Ok(block == ancestor)
        }
    }

    #[test]
    fn native_mining_batch_needs_finalized_close_at_its_own_parent() {
        let [genesis, close, parent, later, sibling, unknown] = [0, 1, 2, 3, 4, 5].map(|id| Hash64::from_bytes([id; 64]));
        let history = SelectedParents(vec![(close, genesis), (parent, close), (later, parent), (sibling, genesis)]);
        let check = |history: &SelectedParents, generation, finalized| {
            let snapshot = NativeSettlementSnapshotV1 {
                version: 1,
                ruleset_id: Default::default(),
                policy_id: genesis,
                retirement_daa: 0,
                generation,
                frontier: Some(generation),
                latest: Some(generation),
                safe: finalized,
                finalized,
                depth: 1,
                unique_work: "1".into(),
                stop: None,
            };
            PublicationView::Finalized(snapshot).check(history, close, parent)
        };
        check(&history, parent, Some(close)).unwrap();
        for (generation, finalized) in [(parent, None), (parent, Some(genesis)), (later, Some(close)), (parent, Some(sibling))] {
            assert_eq!(check(&history, generation, finalized).unwrap_err().kind(), ErrorKind::InvalidData);
        }
        let missing = SelectedParents(vec![(parent, unknown)]);
        assert_eq!(check(&missing, parent, Some(close)).unwrap_err().kind(), ErrorKind::Other);
    }

    #[test]
    fn certificate_must_precede_share_batch_on_its_selected_branch() {
        let [genesis, close, certificate, pre_batch, batch, late, fork, unknown] =
            [0, 1, 2, 3, 4, 5, 6, 7].map(|id| Hash64::from_bytes([id; 64]));
        let history = SelectedParents(vec![
            (close, genesis),
            (certificate, close),
            (pre_batch, certificate),
            (batch, pre_batch),
            (late, batch),
            (fork, close),
        ]);
        let check = |point, receipt, parent| PublicationView::Short { point, certificate: receipt }.check(&history, close, parent);
        check(pre_batch, certificate, pre_batch).unwrap();
        check(pre_batch, pre_batch, pre_batch).unwrap();
        for receipt in [genesis, close, batch, late, fork] {
            assert_eq!(check(pre_batch, receipt, pre_batch).unwrap_err().kind(), ErrorKind::InvalidData);
        }
        assert_eq!(check(late, late, pre_batch).unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(check(pre_batch, unknown, pre_batch).unwrap_err().kind(), ErrorKind::Other);
    }
}
