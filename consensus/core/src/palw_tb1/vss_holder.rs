//! Holder-side BGW VSS cross-check and complaint resolution. The private
//! channel owner authenticates the dealer and peers before delivering values.
use super::{
    Tb1Field,
    qualification::{Tb1Ready, Tb1Roster},
    vss_public::{PublicTranscript, VssBroadcast, VssPublicWindow, read_vss_public, vss_broadcast_message},
};
use crate::{Hash64, api::ConsensusApi};
use std::io;

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn evaluate(poly: &[Tb1Field], coordinate: Tb1Field) -> Tb1Field {
    poly.iter().rev().fold(Tb1Field::from_bytes(&[0; 66]).unwrap(), |value, &c| value.mul_add(coordinate, c))
}

/// Evaluate the holder's row and column at the peer's coordinate.
pub fn cross_check_values(row: &[Tb1Field], column: &[Tb1Field], coordinate: Tb1Field) -> (Tb1Field, Tb1Field) {
    (evaluate(row, coordinate), evaluate(column, coordinate))
}

/// Specialize the bootstrap dealer's bilinear polynomial a + bx + cy + dxy
/// at y=t (row) and x=t (column). Only the recipient sees this pair.
pub fn bootstrap_dealer_pair([a, b, c, d]: [Tb1Field; 4], t: Tb1Field) -> ([Tb1Field; 2], [Tb1Field; 2]) {
    ([c.mul_add(t, a), d.mul_add(t, b)], [b.mul_add(t, a), d.mul_add(t, c)])
}

/// A dealer's private row and column, and cross-checks from the other holders.
/// Pair order follows the sender's row and column.
pub struct VssHolder<'a> {
    roster: Tb1Roster<'a>,
    round: [u8; 64],
    dealer: u32,
    holder: u32,
    row: &'a [Tb1Field],
    column: &'a [Tb1Field],
    received: Vec<Option<(Tb1Field, Tb1Field)>>,
}

impl<'a> VssHolder<'a> {
    pub fn new(
        roster: Tb1Roster<'a>,
        round: [u8; 64],
        dealer: u32,
        holder: u32,
        row: &'a [Tb1Field],
        column: &'a [Tb1Field],
    ) -> io::Result<Self> {
        roster.root().map_err(|_| invalid("invalid private VSS roster"))?;
        let n = roster.coordinates.len();
        if dealer as usize >= n || holder as usize >= n || row.len() != roster.f + 1 || column.len() != roster.f + 1 {
            return Err(invalid("VSS private share dimensions differ from the roster"));
        }
        Ok(Self { roster, round, dealer, holder, row, column, received: vec![None; n] })
    }

    /// Verify that private exchange used the roster and slot of this enrollment.
    pub fn matches_enrollment(
        &self,
        round: &super::freeze::Tb1MiningRound,
        holder: u32,
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey,
    ) -> bool {
        self.round == round.id()
            && self.holder == holder
            && self.roster.root().ok() == Some(round.roster_root)
            && self.roster.holder_keys[holder as usize].as_slice() == key.as_slice()
    }

    pub fn dealer_slot(&self) -> u32 {
        self.dealer
    }

    pub fn cross_check_to(&self, peer: u32) -> Option<(Tb1Field, Tb1Field)> {
        let &coordinate = self.roster.coordinates.get(peer as usize)?;
        Some(cross_check_values(self.row, self.column, coordinate))
    }

    pub fn receive_cross_check(&mut self, peer: u32, values: (Tb1Field, Tb1Field)) -> io::Result<()> {
        let slot = self.received.get_mut(peer as usize).ok_or_else(|| invalid("VSS cross-check sender outside the roster"))?;
        if peer == self.holder || slot.is_some_and(|previous| previous != values) {
            return Err(invalid("invalid or conflicting VSS cross-check sender"));
        }
        *slot = Some(values);
        Ok(())
    }

    fn require_complete_exchange(&self) -> io::Result<()> {
        if self.received.iter().enumerate().any(|(peer, value)| peer != self.holder as usize && value.is_none()) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "missing private VSS cross-check"));
        }
        Ok(())
    }

    fn mismatches(&self) -> impl Iterator<Item = (usize, (Tb1Field, Tb1Field))> + '_ {
        self.received.iter().enumerate().filter_map(|(peer, values)| {
            let (row, column) = (*values)?;
            let outgoing = self.cross_check_to(peer as u32).unwrap();
            ((column, row) != outgoing).then_some((peer, outgoing))
        })
    }

    fn complaints_are_recorded(&self, transcript: &PublicTranscript) -> bool {
        self.mismatches().all(|(peer, outgoing)| transcript.complaints.get(&(self.holder as usize, peer)) == Some(&outgoing))
    }

    pub fn complaint_messages(&self, exchange_end: Hash64) -> io::Result<Vec<Vec<u8>>> {
        self.require_complete_exchange()?;
        Ok(self
            .mismatches()
            .map(|(peer, (row_at_peer, column_at_peer))| {
                vss_broadcast_message(
                    &self.round,
                    self.dealer,
                    self.holder,
                    exchange_end,
                    VssBroadcast::Complaint { peer: peer as u32, row_at_peer, column_at_peer },
                )
            })
            .collect())
    }

    pub fn consistent_message(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        window: VssPublicWindow,
        max_span: u64,
    ) -> io::Result<Option<Vec<u8>>> {
        self.require_complete_exchange()?;
        let (transcript, cuts) =
            read_vss_public(native, parent, self.roster, &self.round, self.dealer as usize, window, max_span, false)?;
        self.consistent_from_transcript(&transcript, cuts[2])
    }

    fn consistent_from_transcript(&self, transcript: &PublicTranscript, cut: Hash64) -> io::Result<Option<Vec<u8>>> {
        if !transcript.has_complaints()
            || !transcript.resolved_joint_complaints()
            || !self.complaints_are_recorded(&transcript)
            || transcript.reveals.contains_key(&(self.holder as usize))
        {
            return Ok(None);
        }
        let own_coordinate = self.roster.coordinates[self.holder as usize];
        for (&holder, fields) in &transcript.reveals {
            let (row, column) = fields.split_at(self.roster.f + 1);
            let outgoing = self.cross_check_to(holder as u32).unwrap();
            if outgoing != (evaluate(column, own_coordinate), evaluate(row, own_coordinate)) {
                return Ok(None);
            }
        }
        Ok(Some(vss_broadcast_message(&self.round, self.dealer, self.holder, cut, VssBroadcast::Consistent)))
    }

    /// Obtain the local share and unsigned Ready only after the selected
    /// public decision. A dealer's own reveal replaces the holder's row.
    pub fn ready(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        window: VssPublicWindow,
        max_span: u64,
    ) -> io::Result<Option<(Tb1Field, Tb1Ready<'_>)>> {
        self.require_complete_exchange()?;
        let dealer = self.dealer as usize;
        let (transcript, cuts) = read_vss_public(native, parent, self.roster, &self.round, dealer, window, max_span, true)?;
        Ok(self.ready_from_transcript(&transcript, &cuts, window.consistent_end))
    }

    /// Produce only the public messages required by the selected SCHEDULE phase.
    pub fn schedule_messages(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        timing: &crate::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleTimingPlan,
        max_span: u64,
        mut max_entries: usize,
        local_coefficients: Option<[Tb1Field; 4]>,
    ) -> io::Result<Vec<Vec<u8>>> {
        let scores = [timing.exchange_through, timing.complaints_through, timing.reveals_through, timing.ready_after];
        let blue = native.get_header_blue_score(parent).map_err(io::Error::other)?;
        let Some(phase) = scores.windows(2).position(|w| (w[0]..w[1]).contains(&blue)) else { return Ok(Vec::new()) };
        let (transcripts, cuts) = super::vss_public::schedule_phase_transcripts(
            native,
            parent,
            self.roster,
            &self.round,
            scores,
            max_span,
            &mut max_entries,
            phase,
        )?;
        let transcript = &transcripts[self.dealer as usize];
        if phase == 0 {
            return self.complaint_messages(cuts[0]);
        }
        if phase == 2 {
            self.require_complete_exchange()?;
            return Ok(self.consistent_from_transcript(transcript, cuts[2])?.into_iter().collect());
        }
        if self.dealer != self.holder {
            return Ok(Vec::new());
        }
        let coeff = local_coefficients.ok_or_else(|| invalid("missing SCHEDULE dealer polynomial"))?;
        let mut accused = None;
        for (&(holder, peer), values) in &transcript.complaints {
            let (row, column) = bootstrap_dealer_pair(coeff, self.roster.coordinates[holder]);
            let actual = cross_check_values(&row, &column, self.roster.coordinates[peer]);
            if actual == *values {
                continue;
            }
            if accused.is_some_and(|prior| prior != holder) {
                return Err(invalid("SCHEDULE dealer correction exceeds disclosure budget"));
            }
            accused = Some(holder);
        }
        Ok(accused
            .map(|holder| {
                let (row, column) = bootstrap_dealer_pair(coeff, self.roster.coordinates[holder]);
                vss_broadcast_message(
                    &self.round,
                    self.dealer,
                    self.holder,
                    cuts[1],
                    VssBroadcast::Reveal { holder: holder as u32, row: &row, column: &column },
                )
            })
            .into_iter()
            .collect())
    }

    pub fn schedule_ready(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        round: &crate::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleRound,
        timing: &crate::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleTimingPlan,
        seat: u32,
        key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey,
        max_span: u64,
        mut max_entries: usize,
    ) -> io::Result<Option<(Tb1Field, Tb1Ready<'_>)>> {
        self.require_complete_exchange()?;
        if round.round_ref().as_bytes() != self.round
            || round.timing_plan != timing.commitment()?
            || self.roster.root().map_err(|_| invalid("invalid SCHEDULE roster"))? != round.roster.as_bytes()
            || self.holder != seat
            || self.roster.holder_keys[self.holder as usize].as_slice() != key.as_slice()
        {
            return Err(invalid("private SCHEDULE exchange differs from enrollment"));
        }
        let tip = native.get_header(parent).map_err(io::Error::other)?;
        if tip.hash != parent || !(timing.ready_after..timing.ready_through).contains(&tip.blue_score) {
            return Err(invalid("SCHEDULE Ready signing outside preparation window"));
        }
        let scores = [timing.exchange_through, timing.complaints_through, timing.reveals_through, timing.ready_after];
        let (transcripts, cuts) =
            super::vss_public::schedule_transcripts(native, parent, self.roster, &self.round, scores, max_span, &mut max_entries)?;
        Ok(self.ready_from_transcript(&transcripts[self.dealer as usize], &cuts, timing.ready_after))
    }

    /// The independently funded GC2 round uses the same VSS mathematics and
    /// public wire suite. It receives only a native-read transcript, never a
    /// caller's assertion that dealer exchange or complaints have completed.
    pub fn with_gc2_messages(
        &self,
        history: &super::vss_public::gc2::Gc2VssHistory,
        local_coefficients: Option<[Tb1Field; 4]>,
        mut emit: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> Result<usize, super::vss_public::gc2::Gc2VssError> {
        use super::vss_public::gc2::Gc2VssStage;
        use crate::palw_native_resource_v1::{NativeDecodeErrorV1, reserve_native_pending_requests_v1};
        if !history.matches(&self.round, self.roster) {
            return Err(NativeDecodeErrorV1::Decode(invalid("GC2 public phase differs from private custody")));
        }
        // A four-seat holder emits at most three complaints or one reveal or
        // Consistent message. Retain this workspace through the emit callback.
        let bytes = 6 * (size_of::<Vec<u8>>() + super::vss_public::funding::MAX_PACKET_BYTES);
        let lease = reserve_native_pending_requests_v1(bytes as u64).map_err(NativeDecodeErrorV1::Resource)?;
        let transcript = &history.transcripts[self.dealer as usize];
        let cuts = history.cuts();
        let messages = match history.stage() {
            Gc2VssStage::Complaint => self.complaint_messages(cuts[0]),
            Gc2VssStage::Consistent => {
                self.require_complete_exchange().map_err(NativeDecodeErrorV1::Decode)?;
                self.consistent_from_transcript(transcript, cuts[2]).map(|row| row.into_iter().collect())
            }
            Gc2VssStage::Reveal if self.dealer == self.holder => {
                let coeff = local_coefficients.ok_or_else(|| NativeDecodeErrorV1::Decode(invalid("missing GC2 dealer polynomial")))?;
                let mut accused = None;
                for (&(holder, peer), values) in &transcript.complaints {
                    let (row, column) = bootstrap_dealer_pair(coeff, self.roster.coordinates[holder]);
                    let actual = cross_check_values(&row, &column, self.roster.coordinates[peer]);
                    if actual == *values {
                        continue;
                    }
                    if accused.is_some_and(|prior| prior != holder) {
                        return Err(NativeDecodeErrorV1::Decode(invalid("GC2 dealer correction exceeds original disclosure budget")));
                    }
                    accused = Some(holder);
                }
                Ok(accused
                    .map(|holder| {
                        let (row, column) = bootstrap_dealer_pair(coeff, self.roster.coordinates[holder]);
                        vss_broadcast_message(
                            &self.round,
                            self.dealer,
                            self.holder,
                            cuts[1],
                            VssBroadcast::Reveal { holder: holder as u32, row: &row, column: &column },
                        )
                    })
                    .into_iter()
                    .collect())
            }
            Gc2VssStage::Reveal => Ok(Vec::new()),
            _ => return Err(NativeDecodeErrorV1::Decode(invalid("GC2 public signing requires its original public phase"))),
        }
        .map_err(NativeDecodeErrorV1::Decode)?;
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        for message in &messages {
            emit(message).map_err(NativeDecodeErrorV1::Decode)?;
        }
        Ok(messages.len())
    }

    pub fn gc2_ready(
        &self,
        history: &super::vss_public::gc2::Gc2VssHistory,
    ) -> Result<Option<(Tb1Field, Tb1Ready<'_>)>, super::vss_public::gc2::Gc2VssError> {
        use super::vss_public::gc2::Gc2VssStage;
        use crate::palw_native_resource_v1::NativeDecodeErrorV1;
        if history.stage() != Gc2VssStage::Ready || !history.matches(&self.round, self.roster) {
            return Err(NativeDecodeErrorV1::Decode(invalid("GC2 Ready differs from original private round or phase")));
        }
        self.require_complete_exchange().map_err(NativeDecodeErrorV1::Decode)?;
        Ok(self.ready_from_transcript(&history.transcripts[self.dealer as usize], &history.cuts(), history.end_position()?))
    }

    fn ready_from_transcript(
        &self,
        transcript: &PublicTranscript,
        cuts: &[Hash64; 4],
        end_score: u64,
    ) -> Option<(Tb1Field, Tb1Ready<'_>)> {
        let dealer = self.dealer as usize;
        let end = transcript.dealer_end(self.roster, &self.round, dealer, cuts, end_score)?;
        if !self.complaints_are_recorded(transcript) {
            return None;
        }
        let share = transcript.reveals.get(&(self.holder as usize)).map_or(self.row[0], |fields| fields[0]);
        Some((
            share,
            Tb1Ready {
                round_ref: &self.round,
                dealer_slot: self.dealer as usize,
                holder_slot: self.holder as usize,
                signature: &[],
                position: 0,
                end: end.end,
            },
        ))
    }
}

// The new cycle path uses the existing BGW equations but never instantiates a
// legacy CommonVssEpoch or GateCRound for a repeated execution round.
impl VssHolder<'_> {
    fn fast_cycle_transcript(
        &self,
        keys: &[[u8; 2592]; 4],
        round: Hash64,
        cuts: &[Hash64; 4],
        packets: &[&[u8]],
    ) -> io::Result<PublicTranscript> {
        use super::fast_cycle_vss as cycle;
        if round.as_bytes() != self.round
            || self.roster.holder_keys.len() != 4
            || keys.iter().zip(self.roster.holder_keys).any(|(a, b)| a.as_slice() != b.as_slice())
            || packets.len() > cycle::MAX_PUBLIC_RECORDS
        {
            return Err(invalid("new cycle public view differs from original private round"));
        }
        let mut transcript = PublicTranscript::default();
        let mut previous = None;
        for packet in packets {
            let header = cycle::verify_public_signature(keys, packet)?;
            if header.round != round
                || header.preceding_cut != cuts[header.slot.phase as usize]
                || header.preceding_cut == Hash64::default()
                || previous.is_some_and(|p| p >= header.slot)
            {
                return Err(invalid("new cycle packet changes native cut or canonical order"));
            }
            previous = Some(header.slot);
            if header.slot.dealer as u32 == self.dealer {
                transcript
                    .apply_fast_cycle(keys, &self.round, self.dealer as usize, header.slot.phase, header.preceding_cut, packet, false)
                    .ok_or_else(|| invalid("new cycle public transcript is unresolved or invalid"))?;
            }
        }
        Ok(transcript)
    }

    pub fn fast_cycle_messages(
        &self,
        keys: &[[u8; 2592]; 4],
        round: Hash64,
        cuts: [Hash64; 4],
        phase: u8,
        packets: &[&[u8]],
        local_coefficients: Option<[Tb1Field; 4]>,
    ) -> io::Result<Vec<Vec<u8>>> {
        use super::fast_cycle_vss as cycle;
        if phase > 2 || cuts[phase as usize] == Hash64::default() {
            return Err(invalid("new cycle public phase has no native cut"));
        }
        self.require_complete_exchange()?;
        let transcript = self.fast_cycle_transcript(keys, round, &cuts, packets)?;
        let messages = match phase {
            0 => self.complaint_messages(cuts[0])?,
            2 => self.consistent_from_transcript(&transcript, cuts[2])?.into_iter().collect(),
            1 if self.dealer == self.holder => {
                let coeff = local_coefficients.ok_or_else(|| invalid("new cycle dealer polynomial is missing"))?;
                let mut accused = None;
                for (&(holder, peer), values) in &transcript.complaints {
                    let (row, column) = bootstrap_dealer_pair(coeff, self.roster.coordinates[holder]);
                    if cross_check_values(&row, &column, self.roster.coordinates[peer]) == *values {
                        continue;
                    }
                    if accused.is_some_and(|prior| prior != holder) {
                        return Err(invalid("new cycle correction exceeds one-holder disclosure budget"));
                    }
                    accused = Some(holder);
                }
                accused
                    .map(|holder| {
                        let (row, column) = bootstrap_dealer_pair(coeff, self.roster.coordinates[holder]);
                        cycle::broadcast_message(
                            round,
                            self.dealer,
                            self.holder,
                            cuts[1],
                            VssBroadcast::Reveal { holder: holder as u32, row: &row, column: &column },
                        )
                    })
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        };
        Ok(messages
            .into_iter()
            .map(|mut message| {
                message[..8].copy_from_slice(cycle::PUBLIC_TAG);
                message
            })
            .collect())
    }

    pub fn fast_cycle_ready(
        &self,
        keys: &[[u8; 2592]; 4],
        round: Hash64,
        cuts: [Hash64; 4],
        consistent_blue: u64,
        packets: &[&[u8]],
    ) -> io::Result<Option<(Tb1Field, super::qualification::Tb1VssEnd)>> {
        if cuts.contains(&Hash64::default()) {
            return Err(invalid("new cycle Ready lacks complete accepted phase cuts"));
        }
        self.require_complete_exchange()?;
        let transcript = self.fast_cycle_transcript(keys, round, &cuts, packets)?;
        Ok(self.ready_from_transcript(&transcript, &cuts, consistent_blue).map(|(share, ready)| (share, ready.end)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_uses_the_resolved_dealer_end_and_holds_on_an_unresolved_complaint() {
        let coords = super::super::bootstrap::Tb1BootstrapPlan::coordinates();
        let keys = [0, 1, 2, 3].map(|seed| libcrux_ml_dsa::ml_dsa_87::generate_key_pair([seed; 32]).verification_key);
        let roster = Tb1Roster { coordinates: &coords, holder_keys: &keys, f: 1 };
        let row = [coords[0]; 2];
        let mut holder = VssHolder::new(roster, [4; 64], 1, 0, &row, &row).unwrap();
        assert!(holder.require_complete_exchange().is_err());
        for peer in 1..4 {
            holder.receive_cross_check(peer, holder.cross_check_to(peer).unwrap()).unwrap();
        }
        holder.require_complete_exchange().unwrap();
        let cuts = [1, 2, 3, 4].map(Hash64::from_u64_word);
        let mut transcript = PublicTranscript::default();
        let (share, ready) = holder.ready_from_transcript(&transcript, &cuts, 4).unwrap();
        assert_eq!(share, row[0]);
        assert_eq!(ready.end, transcript.dealer_end(roster, &[4; 64], 1, &cuts, 4).unwrap().end);
        transcript.complaints.insert((0, 1), holder.cross_check_to(1).unwrap());
        assert!(holder.ready_from_transcript(&transcript, &cuts, 4).is_none());
    }
}
