//! Reconstruct only the closed prefix, once per purpose for all four dealers.
//! No future Blue score is synthesized and no previous-branch cut is reused.
use super::*;
use crate::palw_tb1::common_role::handover::generation::{edge_contract::anchor::Projection, selected_edges::Status};

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 selected public phase")
}

pub struct Phase {
    index: usize,
    round: Hash64,
    cut: Hash64,
    cuts: [Hash64; 4],
    transcripts: [Option<PublicTranscript>; 4],
}

impl Phase {
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn round(&self) -> Hash64 {
        self.round
    }
    pub fn cut(&self) -> Hash64 {
        self.cut
    }
    pub fn read(
        native: &dyn ConsensusApi,
        epoch: &CommonVssEpoch,
        projection: &Projection,
        purpose: RecoveryPurpose,
    ) -> io::Result<Option<Self>> {
        let p = purpose.ordinal() as usize;
        let progress = projection.progress();
        let lane = if purpose == RecoveryPurpose::Role {
            &progress.role
        } else if let Ok(Some(pair)) = &progress.paid {
            &pair[p]
        } else {
            return Ok(None);
        };
        let Some((index, last, span)) = lane.publication() else { return Ok(None) };
        // This also rejects proposed, unapplied, stale and mismatched bookings.
        projection.exchange_windows(native, epoch)?;
        let Some((_, _, next)) = projection.next_service_clock(native)? else { return Ok(None) };
        if next[p] != Some(Status::Pending) {
            return Ok(None);
        }
        let round = projection.round(purpose)?;
        let headers = lane.phase_positions();
        let closed = headers[..=index].iter().copied().collect::<Option<Vec<_>>>().ok_or_else(bad)?;
        let blocks = edge_history(native, epoch, purpose, round, &closed, span)?;
        let mut cuts = [Hash64::default(); 4];
        for (slot, header) in cuts.iter_mut().zip(&closed) {
            *slot = Hash64::from_bytes(header.block);
        }
        let roster = PublicRoster::Common(epoch);
        let mut transcripts: [PublicTranscript; 4] = Default::default();
        for (hash, blue) in blocks.into_iter().rev() {
            let phase = closed[1..].partition_point(|h| h.blue < blue);
            if phase >= index {
                return Err(bad());
            }
            let transactions = native.get_tb1_ready_transactions(hash, blue).map_err(io::Error::other)?;
            for tx in transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
                apply_public(&mut transcripts, roster, round, phase, cuts[phase], &tx.payload);
            }
        }
        projection.check_view(native)?;
        Ok(Some(Self { index, round, cut: Hash64::from_bytes(last.block), cuts, transcripts: transcripts.map(Some) }))
    }

    fn take(&mut self, dealer: usize, phase: usize) -> io::Result<PublicTranscript> {
        if self.index != phase {
            return Err(bad());
        }
        self.transcripts.get_mut(dealer).and_then(Option::take).ok_or_else(bad)
    }
    pub fn complaints(&mut self, dealer: usize) -> io::Result<SuccessorComplaints> {
        let rows = self.take(dealer, 1)?.complaints;
        Ok(SuccessorComplaints { round: self.round, dealer, cut: self.cut, rows })
    }
    pub fn consistency(
        &mut self,
        dealer: usize,
        holder: usize,
        row: &[Tb1Field; 2],
        col: &[Tb1Field; 2],
        incoming: &[Option<[Tb1Field; 2]>; 4],
    ) -> io::Result<Option<Vec<u8>>> {
        if holder >= 4 {
            return Err(bad());
        }
        let transcript = self.take(dealer, 2)?;
        Ok(consistency_allowed(&transcript, holder, row, col, incoming)?.then(|| {
            common_broadcast_message(&self.round.as_bytes(), dealer as u32, holder as u32, self.cut, VssBroadcast::Consistent)
        }))
    }
    pub fn ready(
        &mut self,
        dealer: usize,
        holder: usize,
        row: &[Tb1Field; 2],
        col: &[Tb1Field; 2],
        incoming: &[Option<[Tb1Field; 2]>; 4],
    ) -> io::Result<Option<(Tb1VssEnd, Tb1Field)>> {
        if holder >= 4 {
            return Err(bad());
        }
        let transcript = self.take(dealer, 3)?;
        Ok(private_ready_output(transcript, self.cuts, self.round, dealer, holder, row, col, incoming)?.1)
    }
}
