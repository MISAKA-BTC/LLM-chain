//! Selected suffix counters. Only the accepted journal identifies the EXEC
//! lane and the block that actually consumed its permit. Process telemetry,
//! DAA, and submission timestamps cannot serve as substitutes.
use super::{CURSOR, CarrierClockRow, ConsumedCredit, ExecPurpose, TABLE, USED, decode_carrier_cursor};
use crate::{
    Hash64,
    palw_state_v2::PalwDeltaEntryV2,
    palw_tx_profile::is_base,
    pow_layer0::{POW_ALGO_ID_HEARTBEAT_V1, is_palw_attempt_algo_id},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CarrierCounts {
    pub palw: u64,
    pub heartbeat: u64,
    pub base: u64,
    pub other_control: u64,
    pub exec_tx: u64,
    pub exec_slice: u64,
    pub elapsed_ms: u64,
    pub slots: u64,
}

/// Read-only enrichment for the diagnostic RPC. Permit lookup and replay
/// still use the allocation-only view and do not incur the extra debit read.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedSlot {
    slot_ms: u64,
    origin_ms: u64,
    exec_mask: String,
    elapsed_ms: Option<u64>,
    consumption: Option<Consumption>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Consumption {
    carrier: Hash64,
    accepting: Hash64,
    signed_round: u64,
    permit_index: u16,
}

fn consumption(
    data: &[u8],
    view: &super::ScheduleSlotView,
    generation: u64,
    round: u64,
    slot: u64,
) -> std::io::Result<Option<Consumption>> {
    let debit: ConsumedCredit = borsh::from_slice(data)?;
    let hold = &debit.reservation;
    let freeze = &hold.freeze;
    let spend = &debit.spend;
    let bad = || std::io::Error::other("selected debit differs from retained EXEC assignment");
    if debit.accepting == Hash64::default()
        || debit.carrier == Hash64::default()
        || hold.purpose != spend.purpose
        || Some(spend.work) != view.assignment.map(|pair| pair.0)
        || !super::distinct_schedule_blocks(hold.freeze_block, debit.certificate_block, debit.accepting)
        || spend.schedule_id == Hash64::default()
    {
        return Err(bad());
    }
    // A released credit may have been assigned again in a later round.
    // Its debit cannot count as a use of the original slot.
    if (freeze.generation, freeze.round) != (generation, round) {
        if view.schedule_id == Some(spend.schedule_id) {
            return Err(bad());
        }
        return Ok(None);
    }
    if !view.eligible
        || view.assignment != Some((spend.work, spend.purpose))
        || view.schedule_id != Some(spend.schedule_id)
        || spend.slot != slot
        || hold.freeze_block != view.freeze_block
        || freeze.credit_set != view.credit_set
        || freeze.reservation != view.reservation
        || freeze.allocation_policy != view.allocation_policy
        || (freeze.first_slot, freeze.end_slot_exclusive) != (view.first_slot, view.end_slot_exclusive)
    {
        return Err(bad());
    }
    Ok(Some(Consumption {
        carrier: debit.carrier,
        accepting: debit.accepting,
        signed_round: spend.signed_round,
        permit_index: spend.permit_index,
    }))
}

impl super::PalwChainStateV2 {
    pub fn observed_schedule_slot(
        &self,
        generation: u64,
        round: u64,
        slot: u64,
        policy: &super::SchedulePolicy,
    ) -> std::io::Result<Option<super::ScheduleSlotView>> {
        let Some(mut view) = self.retained_schedule_slot(generation, round, slot, policy)? else {
            return Ok(None);
        };
        let data = view.assignment.and_then(|(work, _)| {
            self.kernel_route.as_ref()?.aux.get(&(TABLE, super::key(USED, work)))
        });
        view.observation = Some(SelectedSlot {
            slot_ms: crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1,
            origin_ms: policy.rate_clock.origin_ms(),
            exec_mask: format!("{:016x}", policy.exec_slot_mask),
            elapsed_ms: self.selected_rate_clock_ms()?,
            consumption: match data {
                Some(data) => consumption(data, &view, generation, round, slot)?,
                None => None,
            },
        });
        Ok(Some(view))
    }
}

impl CarrierCounts {
    pub fn controls(self) -> Option<u64> {
        self.palw.checked_add(self.heartbeat)?.checked_add(self.base)?.checked_add(self.other_control)
    }
    pub fn carriers(self) -> Option<u64> {
        self.controls()?.checked_add(self.exec_tx)?.checked_add(self.exec_slice)
    }
}

/// Fold accepting blocks from the tip towards (excluding) the protected
/// prefix. A missing or legacy clock suppresses the entire sample.
#[derive(Default)]
pub struct SuffixReader {
    next: Option<(Hash64, u64, u64, bool)>,
    totals: CarrierCounts,
}

fn point(c: CarrierClockRow) -> (Hash64, u64, u64, bool) {
    (c.block, c.slot, c.clock_ms, c.control)
}

impl SuffixReader {
    pub fn prepend(&mut self, block: Hash64, parent: Hash64, algo: u8, entries: &[PalwDeltaEntryV2]) -> Option<()> {
        let mut head = None;
        let mut last = None;
        let mut pending = None;
        let mut totals = self.totals;
        for entry in entries {
            let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new } = entry else { continue };
            if *table != TABLE {
                continue;
            }
            if let Some(work) = key.strip_prefix(USED) {
                if old.is_some() || pending.is_some() {
                    return None;
                }
                let credit: ConsumedCredit = borsh::from_slice(new.as_deref()?).ok()?;
                if credit.accepting != block
                    || credit.carrier == Hash64::default()
                    || credit.spend.work.as_byte_slice() != work
                    || credit.reservation.purpose != credit.spend.purpose
                {
                    return None;
                }
                pending = Some((credit.carrier, credit.spend.slot, credit.spend.purpose));
            } else if key == CURSOR {
                let before = decode_carrier_cursor(old.as_deref()?).ok()?.1?;
                let after = decode_carrier_cursor(new.as_deref()?).ok()?.1?;
                if after.slot <= before.slot || after.block == before.block || last.is_some_and(|prior| prior != point(before)) {
                    return None;
                }
                head.get_or_insert(before);
                if after.control {
                    if after.block != block || pending.is_some() {
                        return None;
                    }
                    let count = if algo == POW_ALGO_ID_HEARTBEAT_V1 {
                        &mut totals.heartbeat
                    } else if is_base(algo) {
                        &mut totals.base
                    } else if is_palw_attempt_algo_id(algo) {
                        &mut totals.palw
                    } else {
                        &mut totals.other_control
                    };
                    *count = count.checked_add(1)?;
                } else {
                    let (carrier, slot, purpose) = pending.take()?;
                    if carrier != after.block || slot != after.slot {
                        return None;
                    }
                    let count = match purpose {
                        ExecPurpose::Transactions => &mut totals.exec_tx,
                        ExecPurpose::Slice => &mut totals.exec_slice,
                    };
                    *count = count.checked_add(1)?;
                }
                last = Some(point(after));
            }
        }
        let first = head?;
        let end = last?;
        if first.block != parent || end.0 != block || pending.is_some() || self.next.is_some_and(|expected| expected != end) {
            return None;
        }
        totals.slots = totals.slots.checked_add(end.1.checked_sub(first.slot)?)?;
        totals.elapsed_ms = totals.elapsed_ms.checked_add(end.2.checked_sub(first.clock_ms)?)?;
        if totals.carriers()? > totals.slots {
            return None;
        }
        self.next = Some(point(first));
        self.totals = totals;
        Some(())
    }

    pub fn finish(self, prefix: Hash64) -> Option<CarrierCounts> {
        (self.next?.0 == prefix).then_some(self.totals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn row(before: u64, after: u64, control: bool) -> PalwDeltaEntryV2 {
        let clock = |slot, control| {
            Some(borsh::to_vec(&CarrierClockRow { version: 2, block: h(slot), slot, clock_ms: slot * 1000, control }).unwrap())
        };
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: CURSOR.to_vec(), old: clock(before, true), new: clock(after, control) }
    }
    #[test]
    fn imported_exec_precedes_control_and_preserves_the_actual_lane() {
        use super::super::{CreditHold, ScheduleFreeze, ScheduledSpend};
        use crate::palw_state_v2::PalwBondKeyV2;

        let id = Hash64::from_u64_word;
        let producer = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(1), 0));
        let freeze = ScheduleFreeze {
            network: id(2),
            carrier_network: [3; 32],
            policy_generation: 1,
            generation: 4,
            round: 5,
            roster: id(6),
            purpose_domain: id(7),
            credit_set: id(8),
            reservation: id(9),
            allocation_policy: id(10),
            first_slot: 20,
            end_slot_exclusive: 30,
        };
        let spend = ScheduledSpend {
            work: id(11),
            producer,
            slot: 21,
            schedule_id: freeze.schedule_id(id(18), &[20; 32], id(24)),
            signed_anchor: id(13),
            signed_round: 18,
            permit_index: 2,
            header: [14; 32],
            purpose: ExecPurpose::Transactions,
        };

        for purpose in [ExecPurpose::Transactions, ExecPurpose::Slice] {
            let receipt = ConsumedCredit {
                accepting: h(22),
                carrier: h(21),
                certificate_block: h(17),
                certificate_id: h(19),
                reservation: CreditHold { freeze: freeze.clone(), freeze_block: h(18), purpose },
                spend: ScheduledSpend { purpose, ..spend.clone() },
            };
            let mut retained = super::super::ScheduleSlotView {
                freeze_block: h(18),
                credit_set: freeze.credit_set,
                reservation: freeze.reservation,
                allocation_policy: freeze.allocation_policy,
                first_slot: freeze.first_slot,
                end_slot_exclusive: freeze.end_slot_exclusive,
                eligible: true,
                schedule_id: Some(spend.schedule_id),
                assignment: Some((spend.work, purpose)),
                observation: None,
            };
            let raw = borsh::to_vec(&receipt).unwrap();
            let observed = consumption(&raw, &retained, 4, 5, 21).unwrap().unwrap();
            assert_eq!((observed.carrier, observed.accepting), (h(21), h(22)));
            assert!(consumption(&raw, &retained, 4, 5, 22).is_err());
            assert!(consumption(&raw[1..], &retained, 4, 5, 21).is_err());
            retained.schedule_id = Some(h(42));
            assert!(consumption(&raw, &retained, 4, 5, 21).is_err());
            assert!(consumption(&raw, &retained, 4, 6, 21).unwrap().is_none());
            let debit = PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: super::super::key(USED, spend.work),
                old: None,
                new: Some(borsh::to_vec(&receipt).unwrap()),
            };
            let mut close = row(21, 22, true);
            let exec = row(20, 21, false);
            if let (PalwDeltaEntryV2::KernelRouteRow { old, .. }, PalwDeltaEntryV2::KernelRouteRow { new, .. }) = (&mut close, &exec) {
                old.clone_from(new);
            }
            let mut reader = SuffixReader::default();
            let held = PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: super::super::key(super::super::HELD, spend.work),
                old: Some(borsh::to_vec(&receipt.reservation).unwrap()),
                new: None,
            };
            let entries = [held, debit, exec, close];
            let check = super::super::restore::check_debits;
            check(h(22), &entries).unwrap();
            assert!(check(h(23), &entries).is_err());
            assert!(check(h(22), &entries[1..]).is_err());
            assert!(check(h(22), &entries[..2]).is_err());
            assert!(check(h(22), &entries[2..]).is_err());
            reader.prepend(h(22), h(20), POW_ALGO_ID_HEARTBEAT_V1, &entries).unwrap();
            let c = reader.finish(h(20)).unwrap();
            assert_eq!(
                (c.carriers(), c.slots, c.heartbeat, c.exec_tx, c.exec_slice),
                (Some(2), 2, 1, u64::from(purpose == ExecPurpose::Transactions), u64::from(purpose == ExecPurpose::Slice))
            );
            assert!(SuffixReader::default().prepend(h(23), h(20), POW_ALGO_ID_HEARTBEAT_V1, &entries).is_none());
        }
    }
    #[test]
    fn recovery_and_gaps_do_not_make_exec_blocks() {
        let mut s = SuffixReader::default();
        s.prepend(h(7), h(4), POW_ALGO_ID_HEARTBEAT_V1, &[row(4, 7, true)]).unwrap();
        assert!(s.prepend(h(3), h(1), POW_ALGO_ID_HEARTBEAT_V1, &[row(1, 3, true)]).is_none());
        s.prepend(h(4), h(2), crate::pow_layer0::POW_ALGO_ID_PALW_EXEC_V3, &[row(2, 4, true)]).unwrap();
        let counts = s.finish(h(2)).unwrap();
        assert_eq!(
            (counts.slots, counts.elapsed_ms, counts.carriers(), counts.heartbeat, counts.palw, counts.exec_tx),
            (5, 5000, Some(2), 1, 1, 0)
        );
    }
    #[test]
    fn no_inference_from_incomplete_or_unbound_clocks() {
        for rows in [vec![], vec![row(1, 3, false)], vec![row(1, 2, true), row(2, 3, true)], vec![row(3, 1, true)]] {
            assert!(SuffixReader::default().prepend(h(3), h(1), POW_ALGO_ID_HEARTBEAT_V1, &rows).is_none());
        }
    }
}
