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
    let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
    if !native.is_chain_ancestor_of(cut, tip).map_err(io::Error::other)? {
        return Err(invalid("Ready deadline is outside selected history"));
    }
    let receipt = native.palw_tb1_initial_recovery(tip)?.ok_or_else(|| invalid("missing successor receipt"))?;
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
    let roster = PublicRoster::Successor(&receipt);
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
                        && let Some(row) = verify_successor_ready(&tx.payload, &receipt, purpose, dealer, *end, blue)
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
