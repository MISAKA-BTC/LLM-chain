//! Public openings for a certified, not yet active successor. No seat,
//! signing scope, lease or epoch-start packet is created by this read.
use super::super::channel_recovery::Query;
use super::*;
use kaspa_consensus_core::palw_tb1::common_role::handover::{ScheduleOpening, authorization::Statement};

fn queries(assignment: Hash64, blocks: [Hash64; 4], channels: [[Hash64; 3]; 4]) -> [Query; 12] {
    std::array::from_fn(|i| Query {
        assignment,
        seat: (i % 4) as u8,
        purpose: (i / 4) as u8,
        commitment: channels[i % 4][i / 4],
        block: blocks[i % 4],
    })
}

impl Worker {
    pub(in crate::palw_tb1_holder::successor_exchange) fn prepares_channels(&self) -> bool {
        // Preparing a public ROLE channel follows the adopted generation
        // contract, including paid Devnet. It does not require an active
        // Job lease or grant permission to prepare a randomness round.
        matches!(self.terms.version, 4..=6)
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn upcoming_channels(
        &self,
        state: &PalwChainStateV2,
        epoch: &CommonVssEpoch,
        slot: [Hash64; 3],
    ) -> io::Result<Option<[Query; 12]>> {
        Ok(self.certified_successor(state, epoch, slot, false)?.map(|(_, _, _, channels)| channels))
    }

    pub(super) fn certified_successor(
        &self,
        state: &PalwChainStateV2,
        epoch: &CommonVssEpoch,
        slot: [Hash64; 3],
        draining: bool,
    ) -> io::Result<Option<(usize, Statement, ScheduleOpening, [Query; 12])>> {
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        let daa = point.daa_score;
        if !self.prepares_channels() || self.time(daa, !draining).is_err() || !self.staged_scope(daa)
        {
            return Ok(None);
        }
        let [assignment, authority, certificate] = slot;
        let Some(parent) = epoch.authority_id else { return Ok(None) };
        if slot.contains(&Hash64::default())
            || assignment == epoch.assignment
            || authority == parent
            || state.tb1_cohort_successor(parent)? != Some(slot)
            || state.tb1_cohort_authority(assignment)? != Some(authority)
        {
            return Err(invalid("incoming ROLE certificate slot differs from selected predecessor"));
        }
        // A retained activation for a previous mandate cannot prepare its replacement.
        if self.activation.as_ref().is_some_and(|cut| cut.assignment != assignment) {
            return Ok(None);
        }
        let Some(generation) = self.permitted_generation(state, assignment)? else { return Ok(None) };
        if generation == 0 {
            return Ok(None);
        }
        let round = epoch.round_ref(RecoveryPurpose::Role);
        let selected = state.tb1_common_role_assignment(round)?.ok_or(io::ErrorKind::WouldBlock)?;
        if selected.round != round || selected.freeze != assignment || selected.block == certificate {
            return Err(invalid("incoming ROLE result differs from its certified successor"));
        }
        self.check_generation(state, epoch.assignment, assignment, selected.block)?;
        let mut bindings = Vec::with_capacity(4);
        let mut blocks = [Hash64::default(); 4];
        for (seat, elected) in selected.seats.iter().enumerate() {
            let row = state.tb1_common_duty_keys(assignment, seat as u8)?.ok_or(io::ErrorKind::WouldBlock)?;
            let (block, blue) = state.tb1_common_key_point(assignment, seat as u8)?.ok_or(io::ErrorKind::WouldBlock)?;
            if row.operator != elected.operator
                || row.bond != elected.bond
                || blue > point.blue_score
                || block == Hash64::default()
                || row.channels.contains(&Hash64::default())
            {
                return Err(invalid("incoming channel opening differs from the selected seat"));
            }
            blocks[seat] = block;
            bindings.push(row);
        }
        let Some(seat) = self.incoming_seat(Some(generation), assignment, &bindings)? else { return Ok(None) };
        self.check_duty(state, assignment, seat, daa)?;
        // Reopen the exact schedule, four duty bindings and predecessor quorum
        // without pretending the successor is the current CommonVssEpoch.
        let (statement, opening) = Statement::certified_opening(&self.params, state, authority)?;
        if statement.parent_assignment != epoch.assignment
            || statement.role_round != round
            || Some(statement.generation) != epoch.epoch_number.checked_add(1)
        {
            return Err(invalid("incoming channel roster changed generation"));
        }
        Ok(Some((seat, statement, opening, queries(assignment, blocks, std::array::from_fn(|i| bindings[i].channels)))))
    }
}

#[test]
fn successor_openings_keep_the_exact_key_point_across_all_three_purposes() {
    let h = Hash64::from_u64_word;
    let blocks = [h(5), h(8), h(13), h(21)];
    let channels = std::array::from_fn(|seat| std::array::from_fn(|purpose| h((seat * 3 + purpose + 30) as u64)));
    let rows = queries(h(1), blocks, channels);
    for (seat, block) in blocks.into_iter().enumerate() {
        for purpose in 0..3 {
            let query = rows[purpose * 4 + seat];
            assert_eq!(query.assignment, h(1));
            assert_eq!((query.seat, query.purpose), (seat as u8, purpose as u8));
            assert_eq!(query.block, block);
            assert_eq!(query.commitment, channels[seat][purpose]);
            assert_eq!(Query::decode(&query.encode()).unwrap(), query);
        }
    }
}
