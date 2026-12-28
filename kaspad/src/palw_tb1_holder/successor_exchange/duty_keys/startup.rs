//! Prepare only the unique public successor already certified on this branch.
//! Never construct a new vote or reinterpret a storage receipt as authority.
use super::super::epoch_start::StartClock;
use super::*;
use kaspa_consensus_core::palw_tb1::{
    common_role::handover::{self, restart::ledger},
    stage_capacity::Allocation,
};

pub(in super::super) struct Original {
    pub seat: usize,
    pub generation: u64,
    pub packet: Vec<u8>,
    pub record: Vec<u8>,
}

impl Worker {
    /// Before expiry this is a quote for a single unsigned reservation.
    /// During recovery the native opening verifier must already have accepted
    /// this exact body. Reopening an existing duty may use the drain interval.
    pub(in super::super) fn start_original(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        epoch: &CommonVssEpoch,
        daa: u64,
        sending: Option<&[u8]>,
    ) -> io::Result<Option<Original>> {
        let Some(parent) = epoch.authority_id else { return Ok(None) };
        if !self.prepares_channels()
            || !self.staged_scope(daa)
            || self.params.palw_tb1_generation.is_none_or(|rules| rules.restart.is_none())
        {
            return Ok(None);
        }
        self.time(daa, sending.is_none())?;
        let clock = StartClock::read(native, tip, import, daa)?;
        let mut result = None;
        let mut visited = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if std::mem::replace(&mut visited, true) || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let Some(slot) = state.tb1_cohort_successor(parent)? else {
                return if sending.is_some() { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) };
            };
            if !state.tb1_generation_decision(slot[0])?.is_some_and(|d| d.restart_enabled()) {
                return Ok(());
            }
            let Some((seat, statement, opening, _)) = self.certified_successor(state, epoch, slot, sending.is_some())? else {
                if sending.is_some() {
                    return Err(invalid("missing certified TB1 start owner"));
                }
                return Ok(());
            };
            let key = ledger::consumption_key(&statement);
            let row = state.tb1_restart_record(key)?.ok_or_else(|| invalid("missing TB1 restart record"))?;
            // Run the policy/calendar and original-certificate check even when
            // no start is admissible yet. Never query a simulated future DAA.
            let permit = ledger::admission(&self.params, state, &statement, daa)?;
            if row.consumed_at != 0
                || row.consumed_block != Hash64::default()
                || row.certified_block != slot[2]
                || row.authority != slot[1]
                || row.assignment != slot[0]
            {
                return Err(invalid("TB1 successor is consumed or its provenance changed"));
            }
            match sending {
                None => {
                    if permit.is_some()
                        || daa >= statement.deadline_exclusive_daa
                        || daa >= self.binding_end(state, epoch)?.ok_or(io::ErrorKind::WouldBlock)?
                    {
                        return Ok(());
                    }
                    let (blue, actual) = native.palw_tb1_candidate_clock(tip)?;
                    if actual != daa {
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    let old_end = epoch.plan.rounds.iter().map(|r| r.deadline_exclusive_daa).max()
                        .ok_or_else(|| invalid("missing predecessor TB1 schedule"))?;
                    if !handover::restart::all_seats_backed(|seat| {
                        state
                            .tb1_mining_duty_backed(statement.freeze, seat, daa, |p| {
                                native.get_virtual_utxo_entry(*p).map(|u| u.amount)
                            })
                            .map_err(io::Error::other)
                    })? || !Allocation::preview_start(&self.params, state, &statement, &opening, &row, old_end, blue, daa)?
                    {
                        return Ok(());
                    }
                }
                Some(_) if !permit.is_some_and(|p| p.requires_funding()) => return Err(io::ErrorKind::WouldBlock.into()),
                Some(_) => (),
            }
            let mut packet = handover::TAG.to_vec();
            packet.extend_from_slice(statement.role_round.as_byte_slice());
            borsh::to_writer(&mut packet, &opening)?;
            if sending.is_some_and(|signed| signed != packet.as_slice()) {
                return Err(invalid("changed TB1 recovery opening"));
            }
            let certificate = state.tb1_cohort_certificate(slot[0])?.ok_or(io::ErrorKind::WouldBlock)?;
            // Only public selected data. No local keys, signed fee transaction,
            // UTXO inventory or owner secrets enter the replica.
            let record = borsh::to_vec(&(b"TB1REPL1", key, row, certificate, &packet))?;
            result = Some(Original { seat, generation: statement.generation, packet, record });
            Ok(())
        })?;
        if !visited {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        clock.check(native)?;
        Ok(result)
    }
}
