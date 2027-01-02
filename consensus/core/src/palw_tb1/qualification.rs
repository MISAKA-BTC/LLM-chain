//! RFC-0061 §5. Resolve Q from the entire canonical preparation cut. The
//! owning reader supplies the VSS outcomes and signed Ready rows
//! at that cut, and resolves the reserved resources. This projection
//! verifies the holder signatures but does not implement the private VSS protocol.
use super::{Tb1Field, Tb1PolynomialError, check_qualified, check_roster};
use super::{
    freeze::{Tb1MiningPurpose, Tb1MiningRound},
    ready_carrier::{READY_MESSAGE_BYTES, ready_from_block},
    signatures,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeSet, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tb1VssEnd {
    pub transcript_root: [u8; 64],
    pub end_anchor: [u8; 64],
}

/// Position in the owning profile's canonical preparation order (including
/// intra-block order). This is a resolved ordering value, not a wire field.
#[derive(Clone, Copy)]
pub struct Tb1DealerEnd {
    pub end: Tb1VssEnd,
    pub position: u64,
}

#[derive(Clone, Copy)]
pub struct Tb1Ready<'a> {
    pub round_ref: &'a [u8],
    pub dealer_slot: usize,
    pub holder_slot: usize,
    pub signature: &'a [u8],
    pub position: u64,
    pub end: Tb1VssEnd,
}

/// All terminal dealer rows come from the specified round's native cut, in
/// roster order. None means the dealer did not finish VSS successfully there.
/// Ready rows carry their actual acceptance positions in this same ordering.
pub struct Tb1PreparationCut<'a> {
    pub round_ref: &'a [u8],
    pub deadline_position: u64,
    /// Last position covered by the authenticated preparation read, inclusive.
    pub observed_through: u64,
    pub dealer_ends: &'a [Option<Tb1DealerEnd>],
    pub ready: &'a [Tb1Ready<'a>],
}

/// The VSS owner supplies the authenticated terminal rows and the fixed
/// Ready window. Both bounds and dealer positions use selected-chain blue
/// scores. The first Ready block must follow the relevant VSS terminal block.
pub struct Tb1PublishedReadyWindow<'a> {
    pub after_blue_score: u64,
    pub deadline_blue_score: u64,
    pub dealer_ends: &'a [Option<Tb1DealerEnd>],
}

/// Original ML-DSA-87 bootstrap roster in slot order. The successor's ML-DSA-65
/// holder keys are verified against its own recovered roster and RoundRef.
#[derive(Clone, Copy)]
pub struct Tb1Roster<'a> {
    pub coordinates: &'a [Tb1Field],
    pub holder_keys: &'a [MLDSA87VerificationKey],
    pub f: usize,
}

impl Tb1Roster<'_> {
    pub fn root(self) -> Result<[u8; 64], Tb1PolynomialError> {
        check_roster(self.coordinates, self.f)?;
        if self.holder_keys.len() != self.coordinates.len()
            || self.holder_keys.iter().map(|key| key.as_ref()).collect::<BTreeSet<_>>().len() != self.coordinates.len()
        {
            return Err(Tb1PolynomialError::Roster);
        }
        let mut hash = Sha3_512::new();
        hash.update(b"MISAKA/private/TB1/roster/v1");
        hash.update(u32::try_from(self.coordinates.len()).map_err(|_| Tb1PolynomialError::Roster)?.to_be_bytes());
        for (x, key) in self.coordinates.iter().zip(self.holder_keys) {
            hash.update(x.to_bytes());
            hash.update(key.as_slice());
        }
        Ok(hash.finalize().into())
    }
}

pub struct Tb1Qualification<'a> {
    pub(super) round_ref: &'a [u8],
    pub(super) qual_root: [u8; 64],
    pub(super) roster: Tb1Roster<'a>,
    pub(super) preparation_deadline: u64,
    pub(super) dealers: &'a [usize],
}

impl<'a> Tb1Qualification<'a> {
    pub(crate) fn from_schedule_checkpoint(
        roster: Tb1Roster<'a>,
        round_ref: &'a [u8; 64],
        cut: &crate::palw_unified_carrier_and_eligibility_v1::schedule::checkpoint::Cut,
    ) -> std::io::Result<Self> {
        let dealers: &[usize] = match cut.dealers {
            7 => &[0, 1, 2],
            11 => &[0, 1, 3],
            13 => &[0, 2, 3],
            14 => &[1, 2, 3],
            15 => &[0, 1, 2, 3],
            _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid retained qualified dealer set")),
        };
        Ok(Self { round_ref, qual_root: cut.qual, roster, preparation_deadline: cut.deadline, dealers })
    }

    pub(crate) fn roster_root(&self) -> Result<[u8; 64], Tb1PolynomialError> {
        self.roster.root()
    }

    /// Compare the authenticated proposal with every dealer that reached q
    /// distinct holders for its exact VSS end. Resolve the entire cut or fail.
    pub fn resolve(
        roster: Tb1Roster<'a>,
        round_ref: &'a [u8],
        resources_ref: [u8; 64],
        dealers: &'a [usize],
        cut: &Tb1PreparationCut<'_>,
        max_ready_records: usize,
        max_message_bytes: usize,
    ) -> Result<Self, Tb1PolynomialError> {
        Self::resolve_set(roster, round_ref, resources_ref, Some(dealers), cut, max_ready_records, max_message_bytes)
    }

    /// For a four-seat SCHEDULE cut, derive every qualified dealer in a single
    /// verification pass. Other callers may require an exact proposed set.
    pub(crate) fn resolve_set(
        roster: Tb1Roster<'a>,
        round_ref: &'a [u8],
        resources_ref: [u8; 64],
        proposed: Option<&'a [usize]>,
        cut: &Tb1PreparationCut<'_>,
        max_ready_records: usize,
        max_message_bytes: usize,
    ) -> Result<Self, Tb1PolynomialError> {
        use Tb1PolynomialError::*;
        if cut.ready.len() > max_ready_records {
            return Err(PreparationBudget);
        }
        let Tb1Roster { coordinates, holder_keys, f } = roster;
        let roster_root = roster.root()?;
        if let Some(dealers) = proposed {
            check_qualified(coordinates, f, dealers)?;
        } else if f != 1 || coordinates.len() != 4 {
            return Err(QualifiedSet);
        }
        if round_ref.is_empty()
            || cut.round_ref != round_ref
            || cut.observed_through < cut.deadline_position
            || cut.dealer_ends.len() != coordinates.len()
        {
            return Err(PreparationContext);
        }
        let mut supporters = BTreeSet::new();
        let mut counts = vec![0usize; coordinates.len()];
        for row in cut.ready {
            let Some(Some(dealer)) = cut.dealer_ends.get(row.dealer_slot) else { continue };
            if row.round_ref == round_ref
                && row.holder_slot < coordinates.len()
                && row.end == dealer.end
                && dealer.position < row.position
                && row.position <= cut.deadline_position
                && !supporters.contains(&(row.dealer_slot, row.holder_slot))
                && signatures::ready_message(row, max_message_bytes).is_some_and(|msg| {
                    signatures::verify(&holder_keys[row.holder_slot], row.signature, &msg, signatures::READY_CONTEXT)
                })
            {
                supporters.insert((row.dealer_slot, row.holder_slot));
                counts[row.dealer_slot] += 1;
            }
        }
        let q = coordinates.len() - f;
        let complete = counts.iter().enumerate().filter_map(|(i, &count)| (count >= q).then_some(i));
        let dealers = if let Some(dealers) = proposed {
            if !complete.eq(dealers.iter().copied()) {
                return Err(QualifiedSet);
            }
            dealers
        } else {
            let selected: &[usize] = match complete.fold(0u8, |mask, seat| mask | (1 << seat)) {
                0b0111 => &[0, 1, 2],
                0b1011 => &[0, 1, 3],
                0b1101 => &[0, 2, 3],
                0b1110 => &[1, 2, 3],
                0b1111 => &[0, 1, 2, 3],
                _ => return Err(QualifiedSet),
            };
            selected
        };
        // Hash the semantic preparation records in native slot order. Retransmissions
        // and ML-DSA signing randomness do not give the sender another beacon.
        let width = |n: usize| u32::try_from(n).map(u32::to_be_bytes).map_err(|_| PreparationBudget);
        let mut digest = Sha3_512::new();
        digest.update(b"MISAKA/private/TB1/Qualification/v1");
        digest.update(width(round_ref.len())?);
        digest.update(round_ref);
        digest.update(resources_ref);
        digest.update(cut.deadline_position.to_be_bytes());
        digest.update(roster_root);
        for end in cut.dealer_ends {
            match end.filter(|end| end.position <= cut.deadline_position) {
                Some(end) => {
                    digest.update([1]);
                    digest.update(end.position.to_be_bytes());
                    digest.update(end.end.transcript_root);
                    digest.update(end.end.end_anchor);
                }
                None => digest.update([0]),
            }
        }
        digest.update(width(supporters.len())?);
        for (dealer, holder) in supporters {
            digest.update(width(dealer)?);
            digest.update(width(holder)?);
        }
        digest.update(width(dealers.len())?);
        for &dealer in dealers {
            digest.update(width(dealer)?);
        }
        let qual_root = digest.finalize().into();
        Ok(Self { round_ref, qual_root, roster, preparation_deadline: cut.deadline_position, dealers })
    }

    /// Resolve Ready events held by the candidate's selected parent. Fetch
    /// only blocks in the pinned Ready window and use the block score as
    /// acceptance position. The caller owns the VSS end and resource inputs.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_published(
        native: &dyn ConsensusApi,
        parent: Hash64,
        roster: Tb1Roster<'a>,
        round_ref: &'a [u8; 64],
        resources_ref: [u8; 64],
        dealers: &'a [usize],
        window: Tb1PublishedReadyWindow<'_>,
        max_ready_records: usize,
        max_window_span: u64,
    ) -> io::Result<Self> {
        let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
        let span = window.deadline_blue_score.checked_sub(window.after_blue_score).filter(|&span| span != 0);
        if span.is_none_or(|span| span > max_window_span)
            || window.dealer_ends.iter().flatten().any(|end| end.position > window.after_blue_score)
        {
            return Err(invalid("invalid TB1 published Ready window"));
        }

        let mut header = native.get_header(parent).map_err(io::Error::other)?;
        let observed_through = header.blue_score;
        if observed_through < window.deadline_blue_score || observed_through - window.after_blue_score > max_window_span {
            return Err(invalid("TB1 selected parent does not cover the bounded Ready window"));
        }
        let mut published = Vec::new();
        while header.blue_score > window.after_blue_score {
            if header.blue_score <= window.deadline_blue_score {
                let block = native.get_block(header.hash).map_err(io::Error::other)?;
                if block.hash() != header.hash {
                    return Err(invalid("TB1 Ready body differs from the selected header"));
                }
                for row in ready_from_block(&block).filter(|row| row.round_ref == round_ref) {
                    if published.len() == max_ready_records {
                        return Err(invalid("published TB1 Ready records exceed the preparation budget"));
                    }
                    published.push((row.dealer_slot, row.holder_slot, row.end, row.position, row.signature.to_vec()));
                }
            }
            let predecessor = native.get_ghostdag_data(header.hash).map_err(io::Error::other)?.selected_parent;
            let prior = native.get_header(predecessor).map_err(io::Error::other)?;
            if prior.blue_score >= header.blue_score {
                return Err(invalid("TB1 Ready history has a nondecreasing predecessor"));
            }
            header = prior;
        }
        let ready: Vec<_> = published
            .iter()
            .map(|(dealer_slot, holder_slot, end, position, signature)| Tb1Ready {
                round_ref,
                dealer_slot: *dealer_slot,
                holder_slot: *holder_slot,
                end: *end,
                position: *position,
                signature,
            })
            .collect();
        let cut = Tb1PreparationCut {
            round_ref,
            deadline_position: window.deadline_blue_score,
            observed_through,
            dealer_ends: window.dealer_ends,
            ready: &ready,
        };
        Self::resolve(roster, round_ref, resources_ref, dealers, &cut, max_ready_records, READY_MESSAGE_BYTES)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("TB1 published qualification: {error:?}")))
    }

    pub fn dealers(&self) -> &[usize] {
        self.dealers
    }

    pub fn roster(&self) -> Tb1Roster<'_> {
        self.roster
    }

    pub fn round_ref(&self) -> &[u8] {
        self.round_ref
    }

    pub fn root(&self) -> [u8; 64] {
        self.qual_root
    }
}

/// Necessary lower bound for a paid client using parent-committed carriage.
/// A blue-score gap can exclude a schedule, but cannot promise that the
/// selected chain will visit any particular future score.
pub fn check_original_window(
    exec_blue: u64,
    exec_daa_floor: u64,
    release_from: u64,
    release_until: u64,
    panel_blue: u64,
    short_freeze: bool,
) -> io::Result<()> {
    let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
    let (freeze_edges, daa_depth) = if short_freeze {
        // Three selected-parent edges before voting; a separate freeze carrier follows.
        (super::short_freeze::MIN_SELECTED_EDGES + 1, super::short_freeze::MIN_DAA_DEPTH)
    } else {
        // No short-freeze carrier. Other native finality checks still apply.
        (0, 0)
    };
    let release_floor = exec_daa_floor.checked_add(daa_depth).ok_or_else(|| invalid("EXEC stability DAA overflow"))?.max(release_from);
    if release_floor >= release_until {
        return Err(invalid("no EXEC release position after native stability"));
    }
    // Shares are exchanged in parallel. The release batch, certificate,
    // header exposing the processed certificate, and Original need ordered positions.
    let earliest_original = exec_blue
        .checked_add(freeze_edges)
        .and_then(|b| b.checked_add(4))
        .ok_or_else(|| invalid("EXEC to Original blue score overflow"))?;
    if earliest_original >= panel_blue {
        return Err(invalid("no authenticated Original candidate before PANEL close"));
    }
    Ok(())
}

/// The short-freeze carrier itself is gated by release DAA. Each selected
/// edge can advance DAA by at most the ordinary merge-set bound and consumes
/// at least one blue score. Use the clock pair of one actual anchor, including
/// when admission precedes EXEC close. This lower bound and freeze depth may
/// overlap, so the caller checks each against the same PANEL deadline.
pub(super) fn check_short_release_reachable(
    anchor_blue: u64,
    anchor_daa: u64,
    release_from: u64,
    panel_blue: u64,
    max_daa_step: u64,
) -> io::Result<()> {
    if max_daa_step == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "missing DAA progress bound"));
    }
    let edges = release_from.saturating_sub(anchor_daa).div_ceil(max_daa_step);
    // Batch, certificate, observing header and Original follow the freeze carrier.
    if anchor_blue.checked_add(edges).and_then(|blue| blue.checked_add(4)).is_none_or(|original| original >= panel_blue) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "EXEC release DAA leaves no Original before PANEL close"));
    }
    Ok(())
}

#[cfg(test)]
mod original_window_tests {
    use super::{check_original_window, check_short_release_reachable};

    #[test]
    fn late_release_and_close_depth_share_the_same_blue_window() {
        // Earliest Original by freeze depth alone is 108. Moving from DAA
        // 70 to 95 requires five edges even at maximum DAA progress.
        assert!(check_original_window(100, 70, 95, 97, 109, true).is_ok());
        assert!(check_short_release_reachable(100, 70, 95, 109, 5).is_err());
        assert!(check_short_release_reachable(100, 70, 95, 110, 5).is_ok());
        assert!(check_short_release_reachable(100, 70, 96, 110, 5).is_err());
        assert!(check_short_release_reachable(98, 65, 95, 109, 5).is_ok());
        assert!(check_short_release_reachable(100, 70, 95, 110, 0).is_err());
        assert!(check_short_release_reachable(u64::MAX - 2, 70, 71, u64::MAX, 5).is_err());
    }

    #[test]
    fn authenticated_observation_needs_another_candidate_before_panel_close() {
        assert!(check_original_window(100, 70, 71, 72, 108, true).is_err());
        assert!(check_original_window(100, 70, 71, 72, 109, true).is_ok());
        assert!(check_original_window(100, 70, 70, 71, 109, true).is_err());
        assert!(check_original_window(100, 70, 70, 71, 105, false).is_ok());
        assert!(check_original_window(u64::MAX - 2, 70, 71, 72, u64::MAX, true).is_err());
    }
}

pub fn check_panel_schedule(
    purpose: Tb1MiningPurpose,
    first: &Tb1MiningRound,
    first_q: &Tb1Qualification<'_>,
    panel: &Tb1MiningRound,
    panel_q: &Tb1Qualification<'_>,
) -> io::Result<()> {
    if first.purpose != purpose
        || panel.purpose != Tb1MiningPurpose::Panel
        || first.chain_id != panel.chain_id
        || first.close_blue_score >= panel.close_blue_score
        || first.release_from_daa >= panel.release_from_daa
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid private TB1 round pair"));
    }
    for (round, q) in [(first, first_q), (panel, panel_q)] {
        if q.round_ref() != round.id()
            || q.roster().root().ok() != Some(round.roster_root)
            || round.release_from_daa >= round.deadline_exclusive_daa
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "qualification does not match the scheduled round"));
        }
    }
    Ok(())
}

/// The two signed qualification cuts of the private input profile. Dealer
/// termination and resource references are inputs to qualification. The
/// commitment authenticates those inputs as of the preparation block.
#[derive(Clone, Copy)]
pub struct QualifiedExecPanel {
    exec: Tb1MiningRound,
    panel: Tb1MiningRound,
    exec_qual: [u8; 64],
    panel_qual: [u8; 64],
    marker: [u8; 64],
}

#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
struct RetainedRound {
    round: Tb1MiningRound,
    root: [u8; 64],
    coordinates: Vec<[u8; 66]>,
    holder_keys: Vec<[u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN]>,
    faults: u32,
    deadline_position: u64,
    dealers: Vec<u32>,
}

impl RetainedRound {
    fn capture(round: Tb1MiningRound, qualification: &Tb1Qualification<'_>) -> io::Result<Self> {
        let width = |v| u32::try_from(v).map_err(io::Error::other);
        Ok(Self {
            round,
            root: qualification.qual_root,
            coordinates: qualification.roster.coordinates.iter().map(|coordinate| coordinate.to_bytes()).collect(),
            holder_keys: qualification
                .roster
                .holder_keys
                .iter()
                .map(|key| key.as_slice().try_into().expect("ML-DSA-87 verification key width"))
                .collect(),
            faults: width(qualification.roster.f)?,
            deadline_position: qualification.preparation_deadline,
            dealers: qualification.dealers.iter().copied().map(width).collect::<Result<_, _>>()?,
        })
    }

    fn restore(self) -> Option<PreparedTb1Round> {
        let coordinates = self.coordinates.iter().map(Tb1Field::from_bytes).collect::<Option<Vec<_>>>()?;
        let holder_keys = self.holder_keys.into_iter().map(MLDSA87VerificationKey::new).collect();
        let dealers = self.dealers.into_iter().map(|slot| slot as usize).collect();
        Some(PreparedTb1Round {
            round: self.round,
            id: self.round.id(),
            root: self.root,
            coordinates,
            holder_keys,
            faults: self.faults as usize,
            deadline_position: self.deadline_position,
            dealers,
        })
    }
}

/// An authenticated preparation restored from the selected branch's state.
pub struct PreparedTb1Round {
    round: Tb1MiningRound,
    id: [u8; 64],
    root: [u8; 64],
    coordinates: Vec<Tb1Field>,
    holder_keys: Vec<MLDSA87VerificationKey>,
    faults: usize,
    deadline_position: u64,
    dealers: Vec<usize>,
}

impl PreparedTb1Round {
    pub(super) fn dealers(&self) -> &[usize] {
        &self.dealers
    }

    pub fn round(&self) -> Tb1MiningRound {
        self.round
    }

    pub fn qualification(&self) -> Tb1Qualification<'_> {
        Tb1Qualification {
            round_ref: &self.id,
            qual_root: self.root,
            roster: Tb1Roster { coordinates: &self.coordinates, holder_keys: &self.holder_keys, f: self.faults },
            preparation_deadline: self.deadline_position,
            dealers: &self.dealers,
        }
    }
}

#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(crate) struct RetainedExecPanelPreparation {
    exec: RetainedRound,
    panel: RetainedRound,
}

use crate::palw_native_resource_v1::wire::wire_struct;
wire_struct!(RetainedRound; Tb1MiningRound, [u8; 64], Vec<[u8; 66]>, Vec<[u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN]>, u32, u64, Vec<u32>);
wire_struct!(RetainedExecPanelPreparation; RetainedRound, RetainedRound);

impl RetainedExecPanelPreparation {
    pub(crate) fn restore(self) -> Option<(PreparedTb1Round, PreparedTb1Round)> {
        Some((self.exec.restore()?, self.panel.restore()?))
    }
}

/// The owner supplies the two authenticated cuts resolved against their
/// frozen rosters. The candidate must commit the exact qualification pair.
#[derive(Clone)]
pub struct PreparedExecPanelCandidate {
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) rounds: RetainedExecPanelPreparation,
}

impl PreparedExecPanelCandidate {
    pub fn verify(
        chain: [u8; 64],
        parent: Hash64,
        candidate: &Block,
        exec: Tb1MiningRound,
        exec_q: &Tb1Qualification<'_>,
        panel: Tb1MiningRound,
        panel_q: &Tb1Qualification<'_>,
    ) -> io::Result<Self> {
        let rounds = QualifiedExecPanel::new(exec, exec_q, panel, panel_q)?;
        let marker = candidate
            .transactions
            .first()
            .filter(|tx| tx.is_coinbase())
            .and_then(|tx| coinbase_payload_extra_data(&tx.payload))
            .and_then(palw_coinbase_marker);
        if chain != exec.chain_id
            || candidate.header.blue_score >= exec.close_blue_score
            || candidate.header.daa_score >= exec.release_from_daa
            || marker != Some(rounds.commitment())
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "missing joint qualification before EXEC close"));
        }
        Ok(Self {
            block: candidate.hash(),
            parent,
            rounds: RetainedExecPanelPreparation {
                exec: RetainedRound::capture(exec, exec_q)?,
                panel: RetainedRound::capture(panel, panel_q)?,
            },
        })
    }
}

/// The public successor qualification keeps VSS identity and mining closure identity
/// distinct. The holder keys in this view are the actual ML-DSA-65 keys of the
/// selected roster, not the ML-DSA-87 keys used by the bootstrap qualification.
pub struct SuccessorMiningQualification<'a> {
    round: Tb1MiningRound,
    root: [u8; 64],
    pub ready: &'a super::vss_public::successor_ready::RetainedReadyCut,
    pub holders: &'a [super::rebootstrap::RecoveryHolder; 4],
}

impl SuccessorMiningQualification<'_> {
    pub fn round(&self) -> Tb1MiningRound {
        self.round
    }

    pub fn root(&self) -> [u8; 64] {
        self.root
    }
}

pub struct SuccessorExecPanelQualification<'a> {
    pub exec: SuccessorMiningQualification<'a>,
    pub panel: SuccessorMiningQualification<'a>,
}

impl<'a> SuccessorExecPanelQualification<'a> {
    /// Read the public qualification inputs for both rounds. Actual capacity
    /// reservations and a PREPARED inclusion are checked by their native owner.
    pub fn from_ready(
        state: &crate::palw_state_v2::PalwChainStateV2,
        recovery: &'a super::rebootstrap::RecoveryReceipt,
        ready: &'a super::vss_public::successor_ready::JointReadyReceipt,
    ) -> io::Result<Self> {
        use crate::{config::genesis::PALW_T12_GENESIS, palw_attempt_v2::palw_network_domain_v2_for};
        if recovery.statement.genesis != PALW_T12_GENESIS.hash {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "successor qualification requires testnet-12"));
        }
        let chain = palw_network_domain_v2_for(b"testnet-12", Some(recovery.statement.genesis)).as_bytes();
        let roots = state.tb1_successor_qualification_roots(recovery, ready)?;
        let build = |i: usize, purpose| {
            let schedule = &recovery.plan.rounds[i];
            SuccessorMiningQualification {
                round: Tb1MiningRound {
                    chain_id: chain,
                    roster_root: recovery.plan.roster.as_bytes(),
                    role_epoch: recovery.statement.generation,
                    logical_round: i as u64,
                    purpose,
                    schedule_id: recovery.statement.successor.as_bytes(),
                    close_blue_score: schedule.vss_and_freeze_blue[5],
                    release_from_daa: schedule.release_from_daa,
                    deadline_exclusive_daa: schedule.deadline_exclusive_daa,
                },
                root: roots[i],
                ready: &ready.rounds[i],
                holders: &recovery.holders,
            }
        };
        Ok(Self { exec: build(0, Tb1MiningPurpose::Exec), panel: build(1, Tb1MiningPurpose::Panel) })
    }

    pub fn rounds(&self) -> QualifiedExecPanel {
        QualifiedExecPanel::from_roots(self.exec.round, self.exec.root, self.panel.round, self.panel.root)
    }
}

impl QualifiedExecPanel {
    /// Rebuild the qualification of a common-duty cohort from the selected
    /// assignment, its reserved service windows and both verified Ready cuts.
    pub fn from_common_state(
        state: &crate::palw_state_v2::PalwChainStateV2,
        epoch: &super::vss_public::successor_ready::CommonVssEpoch,
    ) -> io::Result<Self> {
        let joint = state
            .tb1_common_joint_ready(epoch.assignment)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing common joint Ready"))?;
        Self::from_common_ready(state, epoch, &joint)
    }

    /// During candidate validation the joint receipt can be verified in
    /// this block. Its block hash cannot be an input to the coinbase marker.
    pub fn from_common_ready(
        state: &crate::palw_state_v2::PalwChainStateV2,
        epoch: &super::vss_public::successor_ready::CommonVssEpoch,
        joint: &super::vss_public::successor_ready::JointReadyReceipt,
    ) -> io::Result<Self> {
        use super::rebootstrap::RecoveryPurpose;
        use crate::{config::genesis::PALW_T12_GENESIS, palw_attempt_v2::palw_network_domain_v2_for};
        let invalid = |why| io::Error::new(io::ErrorKind::InvalidData, why);
        let reservation = state
            .tb1_stage_reservation(epoch.assignment)?
            .filter(|r| r.assignment == epoch.assignment)
            .ok_or_else(|| invalid("missing assignment stage reservation"))?;
        if !joint.matches_common(epoch) {
            return Err(invalid("joint Ready differs from the common assignment"));
        }
        let chain = palw_network_domain_v2_for(b"testnet-12", Some(PALW_T12_GENESIS.hash));
        // A paid Devnet key opening was checked against its native domain at inclusion.
        // Recover that domain from selected-chain records, also after IBD or a handover.
        #[cfg(feature = "private-integration-config")]
        let chain = match state.tb1_common_initial_recovery()? {
            Some(initial) if initial.terms.genesis != PALW_T12_GENESIS.hash => {
                let local = palw_network_domain_v2_for(
                    crate::config::paid_devnet::NETWORK.to_string().as_bytes(),
                    Some(initial.terms.genesis),
                );
                if state.tb1_common_duty_keys(epoch.assignment, 0)?.is_some_and(|key| key.network == local) { local } else { chain }
            }
            _ => chain,
        };
        let pair = |purpose: RecoveryPurpose, kind: Tb1MiningPurpose| -> io::Result<_> {
            let i = purpose.ordinal() as usize;
            let schedule = &epoch.plan.rounds[i];
            let round = Tb1MiningRound {
                chain_id: chain.as_bytes(),
                roster_root: epoch.plan.roster.as_bytes(),
                role_epoch: epoch.epoch_number,
                logical_round: purpose.ordinal(),
                purpose: kind,
                schedule_id: epoch.assignment.as_bytes(),
                close_blue_score: schedule.vss_and_freeze_blue[5],
                release_from_daa: schedule.release_from_daa,
                deadline_exclusive_daa: schedule.deadline_exclusive_daa,
            };
            let domain = if epoch.paid_round(purpose) != epoch.round_ref(purpose) {
                b"MISAKA/TB1/testnet12/common-mining-qualification/v2"
            } else {
                b"MISAKA/TB1/testnet12/common-mining-qualification/v1"
            };
            let mut hash = Sha3_512::new()
                .chain_update(domain)
                .chain_update(round.id())
                .chain_update(reservation.purpose_commitment(purpose).as_byte_slice())
                .chain_update(borsh::to_vec(&joint.rounds[i])?);
            for (key, channels) in epoch.keys.iter().zip(&epoch.channels) {
                hash.update(key);
                hash.update(channels[i].as_byte_slice());
            }
            Ok((round, hash.finalize().into()))
        };
        let (exec, exec_root) = pair(RecoveryPurpose::Exec, Tb1MiningPurpose::Exec)?;
        let (panel, panel_root) = pair(RecoveryPurpose::Panel, Tb1MiningPurpose::Panel)?;
        if exec.close_blue_score >= panel.close_blue_score
            || exec.release_from_daa >= panel.release_from_daa
            || exec.release_from_daa >= exec.deadline_exclusive_daa
            || panel.release_from_daa >= panel.deadline_exclusive_daa
        {
            return Err(invalid("invalid common EXEC/PANEL close or release order"));
        }
        Ok(Self::from_roots(exec, exec_root, panel, panel_root))
    }

    pub fn new(
        exec: Tb1MiningRound,
        exec_q: &Tb1Qualification<'_>,
        panel: Tb1MiningRound,
        panel_q: &Tb1Qualification<'_>,
    ) -> io::Result<Self> {
        check_panel_schedule(Tb1MiningPurpose::Exec, &exec, exec_q, &panel, panel_q)?;
        Ok(Self::from_roots(exec, exec_q.root(), panel, panel_q.root()))
    }

    fn from_roots(exec: Tb1MiningRound, exec_qual: [u8; 64], panel: Tb1MiningRound, panel_qual: [u8; 64]) -> Self {
        let marker = Sha3_512::new()
            .chain_update(b"MISAKA/private/TB1/qualified-exec-panel/v1")
            .chain_update(exec.id())
            .chain_update(exec_qual)
            .chain_update(panel.id())
            .chain_update(panel_qual)
            .finalize()
            .into();
        Self { exec, panel, exec_qual, panel_qual, marker }
    }

    pub fn exec(&self) -> &Tb1MiningRound {
        &self.exec
    }

    pub fn panel(&self) -> &Tb1MiningRound {
        &self.panel
    }

    pub fn exec_qual(&self) -> [u8; 64] {
        self.exec_qual
    }

    pub fn panel_qual(&self) -> [u8; 64] {
        self.panel_qual
    }

    pub fn commitment(&self) -> [u8; 64] {
        self.marker
    }
}
