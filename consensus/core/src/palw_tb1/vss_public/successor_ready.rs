//! Reconstruct all four dealers at the immutable Ready deadline, using only
//! accepted lifecycle records on its selected chain.
use super::*;
use crate::palw_tb1::{ready_carrier::verify_successor_ready, rebootstrap::RecoveryPurpose};

pub struct SuccessorReadyCut {
    pub round: Hash64,
    pub cut: Hash64,
    pub ends: [Option<Tb1VssEnd>; 4],
    pub holders: [BTreeSet<usize>; 4],
}

impl SuccessorReadyCut {
    pub fn qualified_dealers(&self) -> impl Iterator<Item = usize> + '_ {
        self.holders.iter().enumerate().filter_map(|(slot, votes)| (votes.len() >= 3).then_some(slot))
    }
}

pub fn resolve_successor_ready_cut(
    native: &dyn ConsensusApi,
    tip: Hash64,
    cut: Hash64,
    purpose: RecoveryPurpose,
    max_span: u64,
) -> io::Result<SuccessorReadyCut> {
    let receipt = native
        .palw_tb1_initial_recovery(tip)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing successor receipt"))?;
    read_ready_cut(native, tip, cut, purpose, max_span, &receipt)
}

/// Resolve the independent ROLE Ready deadline from the selected tip. A
/// skipped deadline has no cut. A bounded operator query never substitutes
/// a later block or an EXEC/PANEL qualification for missing ROLE evidence.
pub fn selected_role_ready_cut(
    native: &dyn ConsensusApi, tip: Hash64, max_span: u64,
) -> io::Result<Option<SuccessorReadyCut>> {
    let Some(receipt) = native.palw_tb1_initial_recovery(tip)? else { return Ok(None) };
    let purpose = RecoveryPurpose::Role;
    let scores = receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let mut header = native.get_header(tip).map_err(io::Error::other)?;
    if header.hash != tip {
        return Err(io::Error::other("inconsistent selected ROLE tip"));
    }
    if header.blue_score < scores[4] {
        return Ok(None);
    }
    if header.blue_score.checked_sub(scores[0]).is_none_or(|span| span > max_span) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "ROLE Ready history exceeds query limit"));
    }
    while header.blue_score > scores[4] {
        let selected = native.get_ghostdag_data(header.hash).map_err(io::Error::other)?.selected_parent;
        let prior = native.get_header(selected).map_err(io::Error::other)?;
        if prior.hash != selected || prior.blue_score >= header.blue_score {
            return Err(io::Error::other("inconsistent selected ROLE history"));
        }
        header = prior;
    }
    if header.blue_score != scores[4] {
        return Ok(None);
    }
    read_ready_cut(native, tip, header.hash, purpose, max_span, &receipt).map(Some)
}

fn read_ready_cut(
    native: &dyn ConsensusApi,
    tip: Hash64,
    cut: Hash64,
    purpose: RecoveryPurpose,
    max_span: u64,
    receipt: &crate::palw_tb1::rebootstrap::RecoveryReceipt,
) -> io::Result<SuccessorReadyCut> {
    let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
    if !native.is_chain_ancestor_of(cut, tip).map_err(io::Error::other)? {
        return Err(invalid("Ready deadline is outside selected history"));
    }
    let scores = receipt.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let mut header = native.get_header(cut).map_err(io::Error::other)?;
    if header.hash != cut || header.blue_score != scores[4] || scores[4].checked_sub(scores[0]).is_none_or(|span| span > max_span) {
        return Err(invalid("expected bounded successor Ready deadline"));
    }
    let mut blocks = Vec::new();
    let mut cuts = [Hash64::default(); 4];
    loop {
        if let Ok(i) = scores[..4].binary_search(&header.blue_score) {
            cuts[i] = header.hash;
        }
        if header.blue_score == scores[0] {
            break;
        }
        blocks.try_reserve(1).map_err(io::Error::other)?;
        blocks.push((header.hash, header.blue_score));
        let selected = native.get_ghostdag_data(header.hash).map_err(io::Error::other)?.selected_parent;
        let prior = native.get_header(selected).map_err(io::Error::other)?;
        if prior.hash != selected || prior.blue_score >= header.blue_score || prior.blue_score < scores[0] {
            return Err(invalid("missing selected successor exchange boundary"));
        }
        header = prior;
    }
    if cuts.contains(&Hash64::default()) {
        return Err(invalid("missing selected successor VSS phase cut"));
    }
    if !native.is_chain_ancestor_of(receipt.block, cuts[0]).map_err(io::Error::other)? {
        return Err(invalid("successor authorization does not precede the exchange cut"));
    }
    let round = receipt.round_ref(purpose);
    let mut transcripts: [PublicTranscript; 4] = Default::default();
    let mut result = SuccessorReadyCut { round, cut, ends: [None; 4], holders: Default::default() };
    let roster = PublicRoster::Successor(receipt);
    for (hash, blue) in blocks.into_iter().rev() {
        let block = native.get_block(hash).map_err(io::Error::other)?;
        if block.hash() != hash || block.header.blue_score != blue {
            return Err(invalid("wrong successor VSS block"));
        }
        let phase = scores[1..4].partition_point(|&end| end < blue);
        for tx in block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
            if phase == 3 {
                for (dealer, end) in result.ends.iter().enumerate() {
                    if let Some(end) = end
                        && let Some(row) = verify_successor_ready(&tx.payload, receipt, purpose, dealer, *end, blue)
                    {
                        result.holders[dealer].insert(row.holder_slot);
                        break;
                    }
                }
            } else {
                for (dealer, transcript) in transcripts.iter_mut().enumerate() {
                    if phase != 0 && !transcript.has_complaints() {
                        continue;
                    }
                    if let Some(frame) = decode_frame(roster, &tx.payload, &round.as_bytes(), dealer, phase as u8, cuts[phase]) {
                        let _ = transcript.apply(phase as u8, dealer, roster, frame);
                        break;
                    }
                }
            }
        }
        if blue == scores[3] {
            for (dealer, transcript) in transcripts.iter().enumerate() {
                result.ends[dealer] = transcript.passed(3).then(|| Tb1VssEnd {
                    end_anchor: cuts[3].as_bytes(),
                    transcript_root: transcript.root(&round.as_bytes(), dealer, &cuts),
                });
            }
        }
    }
    Ok(result)
}

/// One-time recording of the public qualification evidence, before EXEC freeze.
/// Funding and resource availability are separate checks at the point of use.
pub const JOINT_READY_TAG: &[u8; 8] = b"TB1JRD01";

#[derive(Clone, serde::Serialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedReadyCut {
    pub round: Hash64,
    pub cut: Hash64,
    // Each present row is (transcript root, end anchor) in dealer order.
    pub ends: [Option<(Hash64, Hash64)>; 4],
    pub holder_masks: [u8; 4],
}

impl RetainedReadyCut {
    /// Every qualified column in roster order, including dealers for which a
    /// particular holder missed the public Ready window.
    pub fn qualified_ends(&self) -> impl Iterator<Item = (usize, Tb1VssEnd)> + '_ {
        self.ends.iter().zip(self.holder_masks).enumerate().filter_map(|(dealer, (end, mask))| {
            let (root, anchor) = (*end)?;
            (mask.count_ones() >= 3).then_some((dealer, Tb1VssEnd {
                transcript_root: root.as_bytes(), end_anchor: anchor.as_bytes(),
            }))
        })
    }
}

#[derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct JointReadyReceipt {
    pub block: Hash64,
    pub parent: Hash64,
    pub plan: Hash64,
    pub rounds: [RetainedReadyCut; 2],
}

impl JointReadyReceipt {
    pub fn matches_recovery(&self, recovery: &crate::palw_tb1::rebootstrap::RecoveryReceipt) -> bool {
        self.plan == recovery.statement.successor
            && self.rounds.iter().zip([RecoveryPurpose::Exec, RecoveryPurpose::Panel]).all(|(cut, purpose)| {
                cut.round == recovery.round_ref(purpose)
                    && cut.cut != Hash64::default()
                    && cut.ends.iter().zip(cut.holder_masks).all(|(end, mask)| mask < 16 && (mask == 0 || end.is_some()))
                    && cut.holder_masks.iter().filter(|mask| mask.count_ones() >= 3).count() >= 3
            })
    }
}

/// Recompute a retained dealer output for a holder that still has its
/// authenticated private inputs. Only the exact qualified public end can open it.
#[allow(clippy::too_many_arguments)]
pub fn restore_ready_share(
    native: &dyn ConsensusApi, recovery: &crate::palw_tb1::rebootstrap::RecoveryReceipt,
    purpose: RecoveryPurpose, dealer: usize, holder: usize, end: Tb1VssEnd,
    row: &[Tb1Field; 2], column: &[Tb1Field; 2], incoming: &[Option<[Tb1Field; 2]>; 4],
) -> io::Result<Tb1Field> {
    let scores = recovery.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let anchor = Hash64::from_bytes(end.end_anchor);
    let (cut, outcome) = ready_share_at_cut(native, anchor, recovery, purpose, dealer, holder, row, column, incoming,
        scores[3].checked_sub(scores[0]).ok_or_else(|| io::Error::other("invalid VSS interval"))?)?;
    match outcome {
        Some((replayed, value)) if cut == anchor && replayed == end => Ok(value),
        _ => Err(io::Error::other("private VSS replay differs from joint Ready")),
    }
}

use crate::palw_native_resource_v1::wire::wire_struct;
wire_struct!(RetainedReadyCut; Hash64, Hash64, [Option<(Hash64, Hash64)>; 4], [u8; 4]);
wire_struct!(JointReadyReceipt; Hash64, Hash64, Hash64, [RetainedReadyCut; 2]);

/// Locate both signed deadlines from the known selected parent. The carrier
/// cannot supply a competing branch, a subset of dealers, or a Ready cutoff.
pub fn joint_ready_at_parent(
    native: &dyn ConsensusApi,
    recovery: &crate::palw_tb1::rebootstrap::RecoveryReceipt,
    parent: Hash64,
    candidate: &crate::block::Block,
) -> io::Result<Option<JointReadyReceipt>> {
    let [exec, panel, _] = &recovery.plan.rounds;
    let deadlines = [exec.vss_and_freeze_blue[4], panel.vss_and_freeze_blue[4]];
    if candidate.header.blue_score <= deadlines[0].max(deadlines[1])
        || candidate.header.blue_score >= exec.vss_and_freeze_blue[5]
        || candidate.header.daa_score >= exec.release_from_daa
    {
        return Ok(None);
    }
    let mut header = native.get_header(parent).map_err(io::Error::other)?;
    if header.hash != parent {
        return Err(io::Error::other("inconsistent selected Ready parent"));
    }
    let mut cuts = [None; 2];
    loop {
        for (index, deadline) in deadlines.iter().enumerate() {
            if header.blue_score == *deadline {
                cuts[index] = Some(header.hash);
            }
        }
        if header.blue_score <= deadlines[0].min(deadlines[1]) {
            break;
        }
        let selected = native.get_ghostdag_data(header.hash).map_err(io::Error::other)?.selected_parent;
        let prior = native.get_header(selected).map_err(io::Error::other)?;
        if prior.hash != selected || prior.blue_score >= header.blue_score {
            return Err(io::Error::other("inconsistent selected Ready history"));
        }
        header = prior;
    }
    let [Some(exec_cut), Some(panel_cut)] = cuts else { return Ok(None) };
    let resolve = |purpose: RecoveryPurpose, cut| -> io::Result<Option<RetainedReadyCut>> {
        let scores = recovery.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
        let evidence = read_ready_cut(native, parent, cut, purpose, scores[4] - scores[0], recovery)?;
        if evidence.qualified_dealers().count() < 3 {
            return Ok(None);
        }
        Ok(Some(RetainedReadyCut {
            round: evidence.round,
            cut,
            ends: evidence.ends.map(|end| end.map(|e| (Hash64::from_bytes(e.transcript_root), Hash64::from_bytes(e.end_anchor)))),
            holder_masks: evidence.holders.map(|holders| holders.iter().fold(0u8, |mask, slot| mask | (1u8 << *slot))),
        }))
    };
    let Some(exec) = resolve(RecoveryPurpose::Exec, exec_cut)? else { return Ok(None) };
    let Some(panel) = resolve(RecoveryPurpose::Panel, panel_cut)? else { return Ok(None) };
    Ok(Some(JointReadyReceipt { block: candidate.hash(), parent, plan: recovery.statement.successor, rounds: [exec, panel] }))
}
