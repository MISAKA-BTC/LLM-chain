//! Local greedy selection and Answer consistency over authenticated QF1 records.
use super::{
    ROLES, TreeKind, TreeRoot, VOCAB,
    readout_court::{ReadoutRegistration, read_opening, trace_geometry},
    terminal::{Qf1TerminalContext, TerminalOutcome},
    tir_court::{Coordinate, decode_lane},
};
use crate::{
    palw_state_v2::PalwChainStateV2, palw_tb1::exec_registration::ExecRegistration, palw_tir_admission_v1::PalwTirClassRecordV1,
};
use misaka_palw_tir::{DType, demand::DemandContext};

// Class preimage, the two positions and up to five openings at their maximum path depth.
pub(crate) const MAX_DISCLOSURE_BYTES: usize =
    4 + u16::MAX as usize + 66 + ROLES * 64 + 8 + 25 + 4 + 27 + 2 * (23 + 64 * 4) + 5 * 63 * 64;

pub(crate) fn judge_registered_decision(
    terminal: &Qf1TerminalContext<'_>,
    parent: &PalwChainStateV2,
    registration: &ExecRegistration<'_>,
    wire: &[u8],
) -> Result<TerminalOutcome, &'static str> {
    let (model, record) = ReadoutRegistration::from_native(parent, registration)?;
    model.judge_decision(terminal, record, wire)
}

impl ReadoutRegistration {
    pub fn judge_decision(
        &self,
        terminal: &Qf1TerminalContext<'_>,
        record: &PalwTirClassRecordV1,
        wire: &[u8],
    ) -> Result<TerminalOutcome, &'static str> {
        if wire.len() > MAX_DISCLOSURE_BYTES {
            return Err("QF1 Decision exceeds carrier limit");
        }
        let (space, binding, wire) = self.open_program(record, wire)?;
        let (job, steps, _, trace) = trace_geometry(terminal, &space, self.max_leaves)?;
        let (step, mut wire) = wire.split_first_chunk::<4>().ok_or("missing QF1 Decision step")?;
        let step = u32::from_le_bytes(*step);
        if step >= steps {
            return Err("QF1 Decision step outside Answer");
        }
        let pos = job.prefill - 1 + step;
        let ordinal = 1 + space.running_commit_tiles(&job, pos + 1) + u128::from(step);
        let ordinal = u64::try_from(ordinal).map_err(|_| "QF1 Decision ordinal overflow")?;
        let decision = read_opening(&trace, ordinal, 25, &mut wire)?;
        let answer =
            TreeRoot::from_claimed_digest(terminal.attempt, TreeKind::Answer, u64::from(steps), terminal.roots[1].as_bytes())?;
        let token = u32::from_le_bytes(read_opening(&answer, u64::from(step), 4, &mut wire)?.try_into().unwrap());
        let (_, argmax_node) = binding.argmax();

        if decision[0] != 2
            || decision[1..5] != 20u32.to_le_bytes()
            || decision[5..9] != step.to_le_bytes()
            || decision[9..13] != pos.to_le_bytes()
            || decision[13..17] != token.to_le_bytes()
            || decision[21..25] != u32::from(argmax_node).to_le_bytes()
        {
            if !wire.is_empty() {
                return Err("trailing bytes in QF1 Decision disclosure");
            }
            return Ok(TerminalOutcome::ComputationRefuted);
        }

        let context = DemandContext { pos, occurrence: (space.occurrences().len() - 1) as u16 };
        let coordinate = Coordinate { context, node: argmax_node, tile: 0 };
        let argmax = coordinate.locate(&space, job).ok_or("missing QF1 Decision argmax coordinate")?;
        if argmax.dtype != DType::Idx || argmax.lanes != 1 {
            return Err("QF1 Decision argmax is not a committed index");
        }
        let committed_index = argmax.open(coordinate, &trace, &mut wire)?;
        let selected = u32::from_le_bytes(committed_index.try_into().unwrap());

        let (competitor, tail) = wire.split_first_chunk::<4>().ok_or("missing QF1 Decision competing token")?;
        let competitor = u32::from_le_bytes(*competitor);
        if competitor >= VOCAB {
            return Err("QF1 Decision competing token outside vocabulary");
        }
        wire = tail;
        let node = space.program.logits;
        let mut open_logits = |tile| {
            let coordinate = Coordinate { context, node, tile };
            let geometry = coordinate.locate(&space, job).ok_or("missing QF1 Decision logits coordinate")?;
            if geometry.dtype != DType::I32 {
                return Err("QF1 Decision logits are not committed i32 lanes");
            }
            geometry.open(coordinate, &trace, &mut wire)
        };
        let winner = open_logits(token / 64)?;
        let contender = if token / 64 == competitor / 64 { winner } else { open_logits(competitor / 64)? };
        if !wire.is_empty() {
            return Err("trailing bytes in QF1 Decision disclosure");
        }
        let winner = decode_lane(DType::I32, winner, (token % 64) as usize).ok_or("missing QF1 Decision selected logit")?;
        let contender =
            decode_lane(DType::I32, contender, (competitor % 64) as usize).ok_or("missing QF1 Decision competing logit")?;
        let stated = i32::from_le_bytes(decision[17..21].try_into().unwrap());
        Ok(if selected != token || i128::from(stated) != winner || contender > winner || (contender == winner && competitor < token) {
            TerminalOutcome::ComputationRefuted
        } else {
            TerminalOutcome::ChallengeNotEstablished
        })
    }
}
