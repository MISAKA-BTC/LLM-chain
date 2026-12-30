//! Selected-chain projection of the public phases of BGW VSS (RFC-0061 §5).
//! The round owner pins the roster and phase cuts. Holders run the private
//! protocol before signing Consistent or Ready.
use super::{
    Tb1Field,
    qualification::{Tb1DealerEnd, Tb1Roster, Tb1VssEnd},
    release_batch_carrier::SIGNATURE_BYTES,
    signatures,
};
use crate::{Hash64, api::ConsensusApi, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};
use sha3::{Digest, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub mod funding;
pub mod gc2;
pub mod successor_ready;
pub mod joint_fee;

const TAG: &[u8; 8] = b"TB1VSP01";
pub const VSS_PUBLIC_CONTEXT: &[u8] = b"MISAKA/private/TB1/VSS/public-phase/v1";
const FIELD_BYTES: usize = 66;
const FIXED_BYTES: usize = 8 + 64 + 64 + 4 + 4 + 1;

#[derive(Clone, Copy)]
pub struct VssPublicWindow {
    pub exchange_end: Hash64,
    pub complaints_end: u64,
    pub reveals_end: u64,
    pub consistent_end: u64,
}

pub enum VssBroadcast<'a> {
    Complaint { peer: u32, row_at_peer: Tb1Field, column_at_peer: Tb1Field },
    Reveal { holder: u32, row: &'a [Tb1Field], column: &'a [Tb1Field] },
    Consistent,
}

/// The roster signs this exact envelope, including the preceding phase cut.
/// The sender signs at most once per dealer and message destination.
pub fn vss_broadcast_message(
    round: &[u8; 64],
    dealer: u32,
    sender: u32,
    preceding_cut: Hash64,
    broadcast: VssBroadcast<'_>,
) -> Vec<u8> {
    let mut message = Vec::from(TAG.as_slice());
    message.extend_from_slice(round);
    message.extend_from_slice(preceding_cut.as_byte_slice());
    message.extend_from_slice(&dealer.to_be_bytes());
    message.extend_from_slice(&sender.to_be_bytes());
    match broadcast {
        VssBroadcast::Complaint { peer, row_at_peer, column_at_peer } => {
            message.push(0);
            message.extend_from_slice(&peer.to_be_bytes());
            message.extend_from_slice(&row_at_peer.to_bytes());
            message.extend_from_slice(&column_at_peer.to_bytes());
        }
        VssBroadcast::Reveal { holder, row, column } => {
            message.push(1);
            message.extend_from_slice(&holder.to_be_bytes());
            for field in row.iter().chain(column) {
                message.extend_from_slice(&field.to_bytes());
            }
        }
        VssBroadcast::Consistent => message.push(2),
    }
    message
}

const SUCCESSOR_TAG: &[u8; 8] = b"TB1VSP02";
pub const COMMON_TAG: &[u8; 8] = b"TB1VSP03";
pub const COMMON_PUBLIC_CONTEXT: &[u8] = b"MISAKA/TB1/testnet12/common/VSS/public-phase/v2";

pub fn common_broadcast_message(
    round: &[u8; 64],
    dealer: u32,
    sender: u32,
    preceding_cut: Hash64,
    broadcast: VssBroadcast<'_>,
) -> Vec<u8> {
    let mut bytes = vss_broadcast_message(round, dealer, sender, preceding_cut, broadcast);
    bytes[..8].copy_from_slice(COMMON_TAG);
    bytes
}
pub const SUCCESSOR_PUBLIC_CONTEXT: &[u8] = b"MISAKA/TB1/testnet12/VSS/public-phase/v1";

/// The generation-one envelope has its own tag, signing context and authorized key suite.
pub fn successor_broadcast_message(
    receipt: &super::rebootstrap::RecoveryReceipt,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: u32,
    sender: u32,
    preceding_cut: Hash64,
    broadcast: VssBroadcast<'_>,
) -> Vec<u8> {
    let mut bytes = vss_broadcast_message(&receipt.round_ref(purpose).as_bytes(), dealer, sender, preceding_cut, broadcast);
    bytes[..8].copy_from_slice(SUCCESSOR_TAG);
    bytes
}

#[derive(Clone, Copy)]
enum PublicRoster<'a> {
    Bootstrap(Tb1Roster<'a>),
    Successor(&'a super::rebootstrap::RecoveryReceipt),
    Common(&'a successor_ready::CommonVssEpoch),
    FastCycle(&'a [[u8; 2592]; 4]),
    FastCycleRetained(&'a [[u8; 2592]; 4]),
}
impl PublicRoster<'_> {
    fn dimensions(self) -> (usize, usize) {
        match self {
            Self::Bootstrap(r) => (r.coordinates.len(), r.f),
            Self::Successor(r) => (r.holders.len(), 1),
            Self::Common(epoch) => (epoch.keys.len(), 1),
            Self::FastCycle(keys) | Self::FastCycleRetained(keys) => (keys.len(), 1),
        }
    }
    fn wire(self) -> (&'static [u8; 8], usize) {
        match self {
            Self::Bootstrap(_) => (TAG, SIGNATURE_BYTES),
            Self::Successor(_) => (SUCCESSOR_TAG, 3309),
            Self::Common(_) => (COMMON_TAG, SIGNATURE_BYTES),
            Self::FastCycle(_) | Self::FastCycleRetained(_) => (super::fast_cycle_vss::PUBLIC_TAG, SIGNATURE_BYTES),
        }
    }
    fn verify(self, frame: &PublicFrame<'_>) -> bool {
        match self {
            Self::Bootstrap(r) => r
                .holder_keys
                .get(frame.sender)
                .is_some_and(|key| signatures::verify(key, frame.signature, frame.message, VSS_PUBLIC_CONTEXT)),
            Self::Common(epoch) => epoch.keys.get(frame.sender).is_some_and(|key| {
                signatures::verify(
                    &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*key),
                    frame.signature,
                    frame.message,
                    COMMON_PUBLIC_CONTEXT,
                )
            }),
            Self::FastCycleRetained(keys) => frame.sender < keys.len(),
            Self::FastCycle(keys) => keys.get(frame.sender).is_some_and(|key| {
                signatures::verify(
                    &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*key),
                    frame.signature,
                    frame.message,
                    super::fast_cycle_vss::PUBLIC_CONTEXT,
                )
            }),
            Self::Successor(r) => {
                use libcrux_ml_dsa::ml_dsa_65::{MLDSA65Signature, MLDSA65VerificationKey, portable};
                let key = r.holders.get(frame.sender).map(|h| &h.key);
                let Some(key) = key else { return false };
                let Ok(sig) = frame.signature.try_into() else { return false };
                portable::verify(
                    &MLDSA65VerificationKey::new(*key),
                    frame.message,
                    SUCCESSOR_PUBLIC_CONTEXT,
                    &MLDSA65Signature::new(sig),
                )
                .is_ok()
            }
        }
    }
}

struct PublicFrame<'a> {
    sender: usize,
    body: &'a [u8],
    message: &'a [u8],
    signature: &'a [u8],
}

fn decode_frame<'a>(
    roster: PublicRoster<'_>,
    payload: &'a [u8],
    round: &[u8; 64],
    dealer: usize,
    phase: u8,
    cut: Hash64,
) -> Option<PublicFrame<'a>> {
    let (tag, signature_bytes) = roster.wire();
    let message_len = payload.len().checked_sub(signature_bytes)?;
    let (message, signature) = payload.split_at(message_len);
    if message.len() < FIXED_BYTES
        || !message.starts_with(tag)
        || &message[8..72] != round
        || &message[72..136] != cut.as_byte_slice()
        || u32::from_be_bytes(message[136..140].try_into().ok()?) as usize != dealer
        || message[144] != phase
    {
        return None;
    }
    let sender = u32::from_be_bytes(message[140..144].try_into().ok()?) as usize;
    Some(PublicFrame { sender, body: &message[FIXED_BYTES..], message, signature })
}

#[derive(Default)]
pub(super) struct PublicTranscript {
    pub(super) complaints: BTreeMap<(usize, usize), (Tb1Field, Tb1Field)>,
    pub(super) reveals: BTreeMap<usize, Vec<Tb1Field>>,
    consistent: BTreeSet<usize>,
}

impl PublicTranscript {
    fn apply(&mut self, phase: u8, dealer: usize, roster: PublicRoster<'_>, frame: PublicFrame<'_>) -> Option<()> {
        self.apply_checked(phase, dealer, roster, frame, || true)
    }

    fn apply_schedule(
        &mut self, phase: u8, dealer: usize, roster: Tb1Roster<'_>, frame: PublicFrame<'_>, permit: impl Fn() -> bool,
    ) -> Option<()> {
        // A malformed or already accepted frame never reaches verification.
        // A failed signature or a refusal remains charged to the same
        // operation as enrollment and Ready even when a row is ignored.
        roster.holder_keys.get(frame.sender)?;
        self.apply_checked(phase, dealer, PublicRoster::Bootstrap(roster), frame, permit)
    }

    fn apply_checked(
        &mut self, phase: u8, dealer: usize, roster: PublicRoster<'_>, frame: PublicFrame<'_>, permit: impl Fn() -> bool,
    ) -> Option<()> {
        let verify = || permit() && roster.verify(&frame);
        let (n, f) = roster.dimensions();
        if frame.sender >= n {
            return None;
        }
        if phase == 2 {
            if frame.body.is_empty()
                && !self.reveals.contains_key(&frame.sender)
                && !self.consistent.contains(&frame.sender)
                && verify()
            {
                self.consistent.insert(frame.sender);
            }
            return Some(());
        }
        let (slot, fields) = frame.body.split_first_chunk::<4>()?;
        let slot = u32::from_be_bytes(*slot) as usize;
        if slot >= n {
            return None;
        }
        match phase {
            0 if frame.sender != slot && !self.complaints.contains_key(&(frame.sender, slot)) => {
                let (row, remainder) = fields.split_first_chunk::<FIELD_BYTES>()?;
                let row = Tb1Field::from_bytes(row)?;
                let column = Tb1Field::from_bytes(remainder.try_into().ok()?)?;
                if verify() {
                    self.complaints.insert((frame.sender, slot), (row, column));
                }
            }
            1 if frame.sender == dealer
                && !self.reveals.contains_key(&slot)
                && self.complaints.range((slot, 0)..=(slot, usize::MAX)).next().is_some() =>
            {
                let width = 2 * (f + 1);
                if fields.len() != width * FIELD_BYTES {
                    return None;
                }
                if verify() {
                    let fields = fields
                        .chunks_exact(FIELD_BYTES)
                        .map(|bytes| Tb1Field::from_bytes(bytes.try_into().ok()?))
                        .collect::<Option<Vec<_>>>()?;
                    self.reveals.insert(slot, fields);
                }
            }
            _ => {}
        }
        Some(())
    }

    /// Repeated-cycle bodies use the same BGW adjudication with a distinct
    /// signed tag and round domain. A duplicate or ignored body is not an
    /// accepted action, even if its signature is structurally valid.
    pub(super) fn apply_fast_cycle(
        &mut self,
        keys: &[[u8; 2592]; 4],
        round: &[u8; 64],
        dealer: usize,
        phase: u8,
        cut: Hash64,
        payload: &[u8],
        verify: bool,
    ) -> Option<()> {
        let before = self.complaints.len() + self.reveals.len() + self.consistent.len();
        let roster = if verify { PublicRoster::FastCycle(keys) } else { PublicRoster::FastCycleRetained(keys) };
        let frame = decode_frame(roster, payload, round, dealer, phase, cut)?;
        self.apply(phase, dealer, roster, frame)?;
        (self.complaints.len() + self.reveals.len() + self.consistent.len() == before + 1).then_some(())
    }

    pub(super) fn has_complaints(&self) -> bool {
        !self.complaints.is_empty()
    }

    pub(super) fn resolved_joint_complaints(&self) -> bool {
        self.complaints.iter().all(|(&(i, j), &(row, column))| {
            self.complaints.get(&(j, i)).is_none_or(|&(reverse_row, reverse_column)| {
                (row, column) == (reverse_column, reverse_row) || self.reveals.contains_key(&i) || self.reveals.contains_key(&j)
            })
        })
    }

    fn passed(&self, quorum: usize) -> bool {
        !self.has_complaints() || (self.consistent.len() >= quorum && self.resolved_joint_complaints())
    }

    pub(super) fn dealer_end(
        &self,
        roster: Tb1Roster<'_>,
        round: &[u8; 64],
        dealer: usize,
        cuts: &[Hash64; 4],
        end_score: u64,
    ) -> Option<Tb1DealerEnd> {
        self.passed(roster.coordinates.len() - roster.f).then(|| Tb1DealerEnd {
            position: end_score,
            end: Tb1VssEnd { transcript_root: self.root(round, dealer, cuts), end_anchor: cuts[3].as_bytes() },
        })
    }

    fn root(&self, round: &[u8; 64], dealer: usize, cuts: &[Hash64; 4]) -> [u8; 64] {
        let mut hash = Sha3_512::new()
            .chain_update(b"MISAKA/private/TB1/VSS/public-transcript/v1")
            .chain_update(round)
            .chain_update((dealer as u64).to_be_bytes());
        for cut in cuts {
            hash.update(cut.as_bytes());
        }
        hash.update((self.complaints.len() as u64).to_be_bytes());
        for (&(sender, peer), &(row, column)) in &self.complaints {
            hash.update((sender as u64).to_be_bytes());
            hash.update((peer as u64).to_be_bytes());
            hash.update(row.to_bytes());
            hash.update(column.to_bytes());
        }
        hash.update((self.reveals.len() as u64).to_be_bytes());
        for (&holder, fields) in &self.reveals {
            hash.update((holder as u64).to_be_bytes());
            hash.update((fields.len() as u64).to_be_bytes());
            for field in fields {
                hash.update(field.to_bytes());
            }
        }
        hash.update((self.consistent.len() as u64).to_be_bytes());
        for &holder in &self.consistent {
            hash.update((holder as u64).to_be_bytes());
        }
        hash.finalize().into()
    }
}

/// Resolve a dealer's public outcome at the fixed phase boundaries. A holder
/// still needs its own valid private output before signing Ready for this end.
pub fn resolve_vss_end(
    native: &dyn ConsensusApi,
    parent: Hash64,
    roster: Tb1Roster<'_>,
    round: &[u8; 64],
    dealer: usize,
    window: VssPublicWindow,
    max_span: u64,
) -> io::Result<Option<Tb1DealerEnd>> {
    let (transcript, cuts) = read_vss_public(native, parent, roster, round, dealer, window, max_span, true)?;
    Ok(transcript.dealer_end(roster, round, dealer, &cuts, window.consistent_end))
}

pub(crate) fn schedule_dealer_ends(
    native: &dyn ConsensusApi,
    parent: Hash64,
    roster: Tb1Roster<'_>,
    round: &[u8; 64],
    scores: [u64; 4],
    max_span: u64,
    remaining: &mut usize,
) -> io::Result<[Option<Tb1DealerEnd>; 4]> {
    let (transcripts, cuts) = schedule_transcripts(native, parent, roster, round, scores, max_span, remaining)?;
    Ok(std::array::from_fn(|dealer| transcripts[dealer].dealer_end(roster, round, dealer, &cuts, scores[3])))
}

/// Fold all four dealers in the same acceptance order for Node qualification and private Ready.
pub(super) fn schedule_transcripts(
    native: &dyn ConsensusApi,
    parent: Hash64,
    roster: Tb1Roster<'_>,
    round: &[u8; 64],
    scores: [u64; 4],
    max_span: u64,
    remaining: &mut usize,
) -> io::Result<([PublicTranscript; 4], [Hash64; 4])> {
    schedule_phase_transcripts(native, parent, roster, round, scores, max_span, remaining, 3)
}

pub(super) fn schedule_phase_transcripts(
    native: &dyn ConsensusApi,
    parent: Hash64,
    roster: Tb1Roster<'_>,
    round: &[u8; 64],
    scores: [u64; 4],
    max_span: u64,
    remaining: &mut usize,
    through: usize,
) -> io::Result<([PublicTranscript; 4], [Hash64; 4])> {
    walk_schedule_phases(native, parent, roster, round, scores, max_span, remaining, through, charge_schedule_signature)
}

fn charge_schedule_signature() -> bool {
    crate::pq_accounts::auth_limits::rechecks::signatures(1).is_ok()
}

/// A local fee preview has no child block to charge yet. Traverse exactly
/// the selected public phases, but count attempts in the projected child
/// operation, separate from the opening. Never return a reusable transcript.
pub(crate) fn schedule_vss_may_fit(
    native: &dyn ConsensusApi, parent: Hash64, roster: Tb1Roster<'_>, round: &[u8; 64], scores: [u64; 4],
    max_span: u64, remaining: &mut usize, fits: impl Fn(u64) -> bool,
) -> io::Result<bool> {
    let attempts = std::cell::Cell::new(Some(0u64));
    let permit = || {
        let next = attempts.get().and_then(|n| n.checked_add(1)).filter(|&n| fits(n));
        // A refused attempt cannot be mistaken for an ignored invalid
        // signature. Later rows cannot restart this preview's allowance.
        attempts.set(next);
        next.is_some()
    };
    walk_schedule_phases(native, parent, roster, round, scores, max_span, remaining, 3, permit)?;
    Ok(attempts.get().is_some_and(fits))
}

fn walk_schedule_phases(
    native: &dyn ConsensusApi, parent: Hash64, roster: Tb1Roster<'_>, round: &[u8; 64], scores: [u64; 4],
    max_span: u64, remaining: &mut usize, through: usize, permit: impl Fn() -> bool,
) -> io::Result<([PublicTranscript; 4], [Hash64; 4])> {
    if roster.f != 1 || roster.coordinates.len() != 4 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected SCHEDULE VSS roster"));
    }
    let (cuts, blocks) = phase_history(native, parent, scores, max_span, through)?;
    let mut transcripts: [PublicTranscript; 4] = Default::default();
    let public = PublicRoster::Bootstrap(roster);
    for (hash, blue) in blocks.into_iter().rev() {
        let phase = scores[1..].partition_point(|&end| end < blue);
        if phase != 0 && transcripts.iter().all(|t| !t.has_complaints()) {
            break;
        }
        crate::palw_unified_carrier_and_eligibility_v1::schedule::visit_schedule_carriers(native, hash, remaining, |tx| {
            for (dealer, transcript) in transcripts.iter_mut().enumerate() {
                if phase != 0 && !transcript.has_complaints() {
                    continue;
                }
                if let Some(frame) = decode_frame(public, &tx.payload, round, dealer, phase as u8, cuts[phase]) {
                    let _ = transcript.apply_schedule(phase as u8, dealer, roster, frame, &permit);
                    break;
                }
            }
            Ok(())
        })?;
    }
    Ok((transcripts, cuts))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn read_vss_public(
    native: &dyn ConsensusApi,
    parent: Hash64,
    roster: Tb1Roster<'_>,
    round: &[u8; 64],
    dealer: usize,
    window: VssPublicWindow,
    max_span: u64,
    through_consistent: bool,
) -> io::Result<(PublicTranscript, [Hash64; 4])> {
    roster.root().map_err(|_| io::Error::other("invalid VSS roster"))?;
    read_public(
        native,
        parent,
        PublicRoster::Bootstrap(roster),
        round,
        dealer,
        window,
        max_span,
        if through_consistent { 3 } else { 2 },
        None,
    )
}

/// Resolve the authenticated public termination of one successor dealer. Ready
/// still requires a retained private share and the matching terminal transcript.
pub fn resolve_successor_end(
    native: &dyn ConsensusApi,
    parent: Hash64,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    exchange_end: Hash64,
    max_span: u64,
) -> io::Result<Option<Tb1DealerEnd>> {
    let receipt = native.palw_tb1_initial_recovery(parent)?.ok_or_else(|| io::Error::other("missing successor receipt"))?;
    let schedule = &receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    if native.get_header(exchange_end).map_err(io::Error::other)?.blue_score != schedule[0] {
        return Err(io::Error::other("exchange cut differs from successor schedule"));
    }
    let window = VssPublicWindow { exchange_end, complaints_end: schedule[1], reveals_end: schedule[2], consistent_end: schedule[3] };
    let round = receipt.round_ref(purpose).as_bytes();
    let roster = PublicRoster::Successor(&receipt);
    let (transcript, cuts) = read_public(native, parent, roster, &round, dealer, window, max_span, 3, None)?;
    let (n, f) = roster.dimensions();
    Ok(transcript.passed(n - f).then(|| Tb1DealerEnd {
        position: schedule[3],
        end: Tb1VssEnd { transcript_root: transcript.root(&round, dealer, &cuts), end_anchor: cuts[3].as_bytes() },
    }))
}

/// Only the selected-chain scanner can construct this set of signed complaints.
pub struct SuccessorComplaints {
    round: Hash64,
    dealer: usize,
    cut: Hash64,
    rows: BTreeMap<(usize, usize), (Tb1Field, Tb1Field)>,
}

impl SuccessorComplaints {
    pub fn round(&self) -> Hash64 {
        self.round
    }
    pub fn dealer(&self) -> usize {
        self.dealer
    }
    pub fn cut(&self) -> Hash64 {
        self.cut
    }
    pub fn rows(&self) -> impl Iterator<Item = ((usize, usize), (Tb1Field, Tb1Field))> + '_ {
        self.rows.iter().map(|(&slots, &fields)| (slots, fields))
    }
}

pub fn successor_complaint_cut(
    native: &dyn ConsensusApi,
    parent: Hash64,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    max_span: u64,
) -> io::Result<SuccessorComplaints> {
    let receipt = native.palw_tb1_initial_recovery(parent)?.ok_or_else(|| io::Error::other("missing successor receipt"))?;
    let round = receipt.round_ref(purpose);
    let (transcript, cut) = successor_phase(native, parent, &receipt, purpose, dealer, max_span, 1)?;
    Ok(SuccessorComplaints { round, dealer, cut: cut[1], rows: transcript.complaints })
}

fn successor_phase(
    native: &dyn ConsensusApi,
    parent: Hash64,
    receipt: &super::rebootstrap::RecoveryReceipt,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    max_span: u64,
    last_cut: usize,
) -> io::Result<(PublicTranscript, [Hash64; 4])> {
    let scores = receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let window = VssPublicWindow {
        exchange_end: Hash64::default(),
        complaints_end: scores[1],
        reveals_end: scores[2],
        consistent_end: scores[3],
    };
    let round = receipt.round_ref(purpose);
    let (transcript, cuts) = read_public(
        native,
        parent,
        PublicRoster::Successor(receipt),
        &round.as_bytes(),
        dealer,
        window,
        max_span,
        last_cut,
        Some(scores[0]),
    )?;
    Ok((transcript, cuts))
}

/// Make a Consistent statement only from the selected reveal cut and the
/// holder's complete private exchange for this round.
pub fn successor_consistency(
    native: &dyn ConsensusApi,
    parent: Hash64,
    expected_round: Hash64,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
    max_span: u64,
) -> io::Result<(Hash64, Option<Vec<u8>>)> {
    let receipt = native.palw_tb1_initial_recovery(parent)?.ok_or_else(|| io::Error::other("missing successor receipt"))?;
    let coords = super::bootstrap::Tb1BootstrapPlan::coordinates();
    if expected_round != receipt.round_ref(purpose) || holder >= coords.len() || dealer >= coords.len() {
        return Err(io::Error::other("private exchange differs from selected successor"));
    }
    let (transcript, cut) = successor_phase(native, parent, &receipt, purpose, dealer, max_span, 2)?;
    let cut = cut[2];
    Ok((
        cut,
        consistency_allowed(&transcript, holder, row, column, incoming)?
            .then(|| successor_broadcast_message(&receipt, purpose, dealer as u32, holder as u32, cut, VssBroadcast::Consistent)),
    ))
}

fn consistency_allowed(
    transcript: &PublicTranscript,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
) -> io::Result<bool> {
    let coords = super::bootstrap::Tb1BootstrapPlan::coordinates();
    if !local_complaints_included(transcript, holder, row, column, incoming)? {
        return Ok(false);
    }
    let outgoing = |peer: usize| super::vss_holder::cross_check_values(row, column, coords[peer]);
    if !transcript.has_complaints() || !transcript.resolved_joint_complaints() || transcript.reveals.contains_key(&holder) {
        return Ok(false);
    }
    for (&other, fields) in &transcript.reveals {
        let (r, c) = fields.split_at(2);
        if outgoing(other) != super::vss_holder::cross_check_values(c, r, coords[holder]) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn local_complaints_included(
    transcript: &PublicTranscript,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
) -> io::Result<bool> {
    let coords = super::bootstrap::Tb1BootstrapPlan::coordinates();
    let outgoing = |peer: usize| super::vss_holder::cross_check_values(row, column, coords[peer]);
    for peer in (0..coords.len()).filter(|&peer| peer != holder) {
        let [r, c] = incoming[peer].ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing successor cross-check"))?;
        let own = outgoing(peer);
        if own != (c, r) && transcript.complaints.get(&(holder, peer)) != Some(&own) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn successor_ready_share(
    native: &dyn ConsensusApi,
    parent: Hash64,
    expected_round: Hash64,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
    max_span: u64,
) -> io::Result<(Hash64, Option<(Tb1VssEnd, Tb1Field)>)> {
    let receipt = native.palw_tb1_initial_recovery(parent)?.ok_or_else(|| io::Error::other("missing successor receipt"))?;
    if expected_round != receipt.round_ref(purpose) {
        return Err(io::Error::other("private exchange differs from selected successor"));
    }
    ready_share_at_cut(native, parent, &receipt, purpose, dealer, holder, row, column, incoming, max_span)
}

/// Replay the private holder output against the public VSS history at the
/// supplied cut. The live preparation and cold recovery use the same rule.
#[allow(clippy::too_many_arguments)]
fn ready_share_at_cut(
    native: &dyn ConsensusApi,
    parent: Hash64,
    receipt: &super::rebootstrap::RecoveryReceipt,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
    max_span: u64,
) -> io::Result<(Hash64, Option<(Tb1VssEnd, Tb1Field)>)> {
    if holder >= receipt.holders.len() || dealer >= receipt.holders.len() {
        return Err(io::Error::other("unknown successor VSS slot"));
    }
    let expected_round = receipt.round_ref(purpose);
    let (transcript, cuts) = successor_phase(native, parent, receipt, purpose, dealer, max_span, 3)?;
    private_ready_output(transcript, cuts, expected_round, dealer, holder, row, column, incoming)
}

/// A selected common duty may derive a Ready share only from its own authenticated exchange
/// and the dealer transcript and cut reconstructed on the current selected chain.
pub fn common_ready_share(
    native: &dyn ConsensusApi,
    parent: Hash64,
    epoch: &successor_ready::CommonVssEpoch,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
    max_span: u64,
) -> io::Result<(Hash64, Option<(Tb1VssEnd, Tb1Field)>)> {
    if holder >= epoch.keys.len() || dealer >= epoch.keys.len() {
        return Err(io::Error::other("unknown common duty VSS seat"));
    }
    let round = epoch.round_ref(purpose);
    let (transcript, cuts) = common_phase(native, parent, epoch, purpose, dealer, max_span, 3)?;
    private_ready_output(transcript, cuts, round, dealer, holder, row, column, incoming)
}

fn common_phase(
    native: &dyn ConsensusApi,
    parent: Hash64,
    epoch: &successor_ready::CommonVssEpoch,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    max_span: u64,
    last_cut: usize,
) -> io::Result<(PublicTranscript, [Hash64; 4])> {
    if !epoch.permits_scheduled_purpose(purpose) {
        return Err(io::Error::other("direct service has no scheduled paid VSS transcript"));
    }
    let scores = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let window = VssPublicWindow {
        exchange_end: Hash64::default(),
        complaints_end: scores[1],
        reveals_end: scores[2],
        consistent_end: scores[3],
    };
    let round = epoch.round_ref(purpose);
    let (transcript, cuts) = read_public(
        native,
        parent,
        PublicRoster::Common(epoch),
        &round.as_bytes(),
        dealer,
        window,
        max_span,
        last_cut,
        Some(scores[0]),
    )?;
    if !native.is_chain_ancestor_of(epoch.activated_at, cuts[0]).map_err(io::Error::other)? {
        return Err(io::Error::other("common operational keys did not precede exchange cutoff"));
    }
    Ok((transcript, cuts))
}

pub fn common_exchange_cut(
    native: &dyn ConsensusApi,
    parent: Hash64,
    epoch: &successor_ready::CommonVssEpoch,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    max_span: u64,
) -> io::Result<Hash64> {
    Ok(common_phase(native, parent, epoch, purpose, dealer, max_span, 0)?.1[0])
}

pub fn common_complaint_cut(
    native: &dyn ConsensusApi,
    parent: Hash64,
    epoch: &successor_ready::CommonVssEpoch,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    max_span: u64,
) -> io::Result<SuccessorComplaints> {
    let (transcript, cuts) = common_phase(native, parent, epoch, purpose, dealer, max_span, 1)?;
    Ok(SuccessorComplaints { round: epoch.round_ref(purpose), dealer, cut: cuts[1], rows: transcript.complaints })
}

pub fn common_consistency(
    native: &dyn ConsensusApi,
    parent: Hash64,
    epoch: &successor_ready::CommonVssEpoch,
    purpose: super::rebootstrap::RecoveryPurpose,
    dealer: usize,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
    max_span: u64,
) -> io::Result<Option<Vec<u8>>> {
    if holder >= epoch.keys.len() {
        return Err(io::Error::other("unknown common VSS holder"));
    }
    let (transcript, cuts) = common_phase(native, parent, epoch, purpose, dealer, max_span, 2)?;
    Ok(consistency_allowed(&transcript, holder, row, column, incoming)?.then(|| {
        common_broadcast_message(&epoch.round_ref(purpose).as_bytes(), dealer as u32, holder as u32, cuts[2], VssBroadcast::Consistent)
    }))
}

fn private_ready_output(
    transcript: PublicTranscript,
    cuts: [Hash64; 4],
    expected_round: Hash64,
    dealer: usize,
    holder: usize,
    row: &[Tb1Field; 2],
    column: &[Tb1Field; 2],
    incoming: &[Option<[Tb1Field; 2]>; 4],
) -> io::Result<(Hash64, Option<(Tb1VssEnd, Tb1Field)>)> {
    if !local_complaints_included(&transcript, holder, row, column, incoming)? || !transcript.passed(3) {
        return Ok((cuts[3], None));
    }
    let value = transcript.reveals.get(&holder).map_or(row[0], |fields| fields[0]);
    Ok((
        cuts[3],
        Some((
            Tb1VssEnd { transcript_root: transcript.root(&expected_round.as_bytes(), dealer, &cuts), end_anchor: cuts[3].as_bytes() },
            value,
        )),
    ))
}

fn read_public(
    native: &dyn ConsensusApi,
    parent: Hash64,
    roster: PublicRoster<'_>,
    round: &[u8; 64],
    dealer: usize,
    window: VssPublicWindow,
    max_span: u64,
    last_cut: usize,
    scheduled_start: Option<u64>,
) -> io::Result<(PublicTranscript, [Hash64; 4])> {
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidData, why);
    let start = match scheduled_start {
        Some(score) => score,
        None => native.get_header(window.exchange_end).map_err(io::Error::other)?.blue_score,
    };
    let boundaries = [start, window.complaints_end, window.reveals_end, window.consistent_end];
    if dealer >= roster.dimensions().0 {
        return Err(invalid("invalid VSS dealer"));
    }
    let (cuts, blocks) = phase_history(native, parent, boundaries, max_span, last_cut)?;
    if scheduled_start.is_none() && cuts[0] != window.exchange_end {
        return Err(invalid("VSS exchange cutoff differs from the selected branch"));
    }
    let mut transcript = PublicTranscript::default();
    for (hash, blue) in blocks.into_iter().rev() {
        let phase = boundaries[1..].partition_point(|&end| end < blue);
        if phase != 0 && transcript.complaints.is_empty() {
            break;
        }
        let block = native.get_block(hash).map_err(io::Error::other)?;
        if block.hash() != hash {
            return Err(invalid("VSS body differs from the selected header"));
        }
        for tx in block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
            if let Some(frame) = decode_frame(roster, &tx.payload, round, dealer, phase as u8, cuts[phase]) {
                let _ = transcript.apply(phase as u8, dealer, roster, frame);
            }
        }
    }
    Ok((transcript, cuts))
}

fn phase_history(
    native: &dyn ConsensusApi,
    parent: Hash64,
    boundaries: [u64; 4],
    max_span: u64,
    last_cut: usize,
) -> io::Result<([Hash64; 4], Vec<(Hash64, u64)>)> {
    let invalid = |why| io::Error::new(io::ErrorKind::InvalidData, why);
    let start = boundaries[0];
    let mut header = native.get_header(parent).map_err(io::Error::other)?;
    let last_score = boundaries[last_cut];
    if !boundaries.windows(2).all(|scores| scores[0] < scores[1])
        || header.blue_score < last_score
        || header.blue_score - start > max_span
    {
        return Err(invalid("invalid VSS phase window"));
    }
    let mut cuts = [Hash64::default(); 4];
    let mut blocks = Vec::new();
    while header.blue_score >= start {
        if let Ok(index) = boundaries.binary_search(&header.blue_score) {
            cuts[index] = header.hash;
        }
        if header.blue_score == start {
            break;
        }
        if header.blue_score <= last_score {
            blocks.push((header.hash, header.blue_score));
        }
        let selected = native.get_ghostdag_data(header.hash).map_err(io::Error::other)?.selected_parent;
        let prior = native.get_header(selected).map_err(io::Error::other)?;
        if prior.blue_score >= header.blue_score {
            return Err(invalid("nondecreasing VSS history predecessor"));
        }
        header = prior;
    }
    if cuts[..=last_cut].contains(&Hash64::default()) {
        return Err(invalid("VSS phase cuts absent from the selected branch"));
    }
    Ok((cuts, blocks))
}

#[cfg(test)]
mod schedule_auth_tests {
    use super::*;
    use crate::{
        palw_tb1::bootstrap::Tb1BootstrapPlan,
        pq_accounts::auth_limits::{Block, Scheme, rechecks, with_source_preparation},
    };
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;

    #[test]
    fn schedule_vss_counts_all_attempted_phases_but_not_skipped_or_bootstrap_rows() {
        let coordinates = Tb1BootstrapPlan::coordinates();
        let keys = std::array::from_fn::<_, 4, _>(|_| MLDSA87VerificationKey::new([0; 2592]));
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
        let round = [8; 64];
        let cut = Hash64::from_u64_word(7);
        let send = |transcript: &mut PublicTranscript, phase, sender, broadcast| {
            let mut raw = vss_broadcast_message(&round, 0, sender, cut, broadcast);
            raw.extend_from_slice(&[0; SIGNATURE_BYTES]);
            let frame = decode_frame(PublicRoster::Bootstrap(roster), &raw, &round, 0, phase, cut).unwrap();
            let _ = transcript.apply_schedule(phase, 0, roster, frame, charge_schedule_signature);
        };
        let complaint = || VssBroadcast::Complaint { peer: 2, row_at_peer: coordinates[0], column_at_peer: coordinates[1] };
        let mut budget = Block::default();
        let mut transcript = PublicTranscript::default();
        with_source_preparation(Some(&mut budget), || {
            send(&mut transcript, 0, 1, complaint());
            send(&mut transcript, 0, 1, complaint());
            // Restore a previously accepted complaint. The same sender
            // and destination are no longer verified in this phase.
            transcript.complaints.insert((1, 2), (coordinates[0], coordinates[1]));
            send(&mut transcript, 0, 1, complaint());
            send(&mut transcript, 1, 0, VssBroadcast::Reveal {
                holder: 1, row: &coordinates[..2], column: &coordinates[2..],
            });
            send(&mut transcript, 2, 3, VssBroadcast::Consistent);
            send(&mut transcript, 2, 4, VssBroadcast::Consistent);
            let mut raw = vss_broadcast_message(&round, 0, 3, cut, VssBroadcast::Consistent);
            raw.extend_from_slice(&[0; SIGNATURE_BYTES]);
            let view = PublicRoster::Bootstrap(roster);
            let frame = decode_frame(view, &raw, &round, 0, 2, cut).unwrap();
            let _ = transcript.apply(2, 0, view, frame);
        }).unwrap();
        assert_eq!(budget.used(), Scheme::MlDsa87.cost().times(4).unwrap());
        let prior = budget.used();
        // Eight enrollment checks plus nine Ready rows leave one slot.
        assert!(with_source_preparation(Some(&mut budget), || {
            rechecks::signatures(17).unwrap();
            send(&mut transcript, 2, 3, VssBroadcast::Consistent);
            send(&mut transcript, 2, 3, VssBroadcast::Consistent);
        }).is_err());
        assert_eq!(budget.used(), prior);
    }
}
