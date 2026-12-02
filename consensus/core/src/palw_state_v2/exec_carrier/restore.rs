//! Cross-index checks for cold checkpoints and typed pruning carriages.
use super::{
    CURSOR, ConsumedCredit, CreditHold, HELD, LOCK, ROUND_FREEZE, ScheduleFreeze, TABLE, USED, VOID,
};
use crate::{
    Hash64,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_state_v2::moe3_award::{AwardReceipt, row},
};
use std::{
    collections::BTreeSet,
    io::{self, Error, ErrorKind},
};

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "inconsistent EXEC credit snapshot")
}

fn required<T: borsh::BorshDeserialize>(
    route: &PalwKernelRouteStateV1,
    key: Vec<u8>,
) -> io::Result<T> {
    borsh::from_slice(route.aux.get(&(TABLE, key)).ok_or_else(invalid)?)
}

fn rows<'a>(
    route: &'a PalwKernelRouteStateV1,
    prefix: &'a [u8],
) -> impl Iterator<Item = (&'a [u8], &'a [u8])> {
    route
        .aux
        .range((TABLE, prefix.to_vec())..)
        .take_while(move |((table, key), _)| *table == TABLE && key.starts_with(prefix))
        .map(move |((_, key), raw)| (&key[prefix.len()..], raw.as_slice()))
}

fn id(raw: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(raw.try_into().map_err(|_| invalid())?))
}

fn validate_hold(
    route: &PalwKernelRouteStateV1,
    work: Hash64,
    hold: &CreditHold,
) -> io::Result<()> {
    let freeze = &hold.freeze;
    let sealed: (Hash64, ScheduleFreeze) = required(
        route,
        [
            ROUND_FREEZE,
            &freeze.generation.to_be_bytes(),
            &freeze.round.to_be_bytes(),
        ]
        .concat(),
    )?;
    let lock: Hash64 = required(
        route,
        [
            LOCK,
            work.as_byte_slice(),
            freeze.reservation.as_byte_slice(),
        ]
        .concat(),
    )?;
    if lock != hold.freeze_block || sealed.0 != hold.freeze_block || sealed.1 != *freeze {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn check_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    // Missing issuance rows are valid for awards predating the profile. Every
    // present issuance must have its own work pointer and paid award.
    for (work, raw) in rows(route, b"MOE3e") {
        let work = id(work)?;
        let expiry: u64 = borsh::from_slice(raw)?;
        let claim: Hash64 = required(route, row(b'w', work.as_byte_slice()))?;
        let award: AwardReceipt = required(route, row(b'r', claim.as_byte_slice()))?;
        if expiry == 0 || award.work != work {
            return Err(invalid());
        }
    }

    let mut cursor = None;
    for (suffix, raw) in rows(route, CURSOR) {
        if !suffix.is_empty() {
            return Err(invalid());
        }
        cursor = Some(borsh::from_slice::<u64>(raw)?);
    }
    // Released holds leave their lock and round freeze in history.
    let mut locks = BTreeSet::new();
    let mut freezes = BTreeSet::new();
    for (coords, raw) in rows(route, ROUND_FREEZE) {
        let (block, freeze): (Hash64, ScheduleFreeze) = borsh::from_slice(raw)?;
        if coords
            != [freeze.generation.to_be_bytes(), freeze.round.to_be_bytes()]
                .concat()
                .as_slice()
            || freeze.network.as_bytes() != route.header.policy.network_domain
            || freeze.first_slot >= freeze.end_slot_exclusive
            || cursor.is_none()
        {
            return Err(invalid());
        }
        freezes.insert((block, freeze.reservation));
    }
    for (suffix, raw) in rows(route, LOCK) {
        let (work, reservation) = suffix.split_at_checked(64).ok_or_else(invalid)?;
        let block: Hash64 = borsh::from_slice(raw)?;
        let _: u64 = required(route, row(b'e', id(work)?.as_byte_slice()))?;
        locks.insert((block, id(reservation)?));
    }
    if locks != freezes {
        return Err(invalid());
    }

    let mut stages = BTreeSet::new();
    let mut spent_slots = BTreeSet::new();
    for prefix in [HELD, VOID, USED] {
        for (work, raw) in rows(route, prefix) {
            let work = id(work)?;
            let _: u64 = required(route, row(b'e', work.as_byte_slice()))?;
            let last_slot = cursor.ok_or_else(invalid)?;
            if !stages.insert(work) {
                return Err(invalid());
            }
            if prefix == HELD {
                validate_hold(route, work, &borsh::from_slice(raw)?)?;
            } else if prefix == USED {
                let used: ConsumedCredit = borsh::from_slice(raw)?;
                let hold = &used.reservation;
                validate_hold(route, work, hold)?;
                let claim: Hash64 = required(route, row(b'w', work.as_byte_slice()))?;
                let award: AwardReceipt = required(route, row(b'r', claim.as_byte_slice()))?;
                if used.spend.work != work
                    || used.certificate_block == hold.freeze_block
                    || used.spend.producer != award.miner
                    || (used.spend.purpose == super::ExecPurpose::Slice && used.accepting == used.carrier)
                    || used.spend.purpose != hold.purpose
                    || used.spend.slot > last_slot
                    || !(hold.freeze.first_slot..hold.freeze.end_slot_exclusive)
                        .contains(&used.spend.slot)
                    || !spent_slots.insert(used.spend.slot)
                {
                    return Err(invalid());
                }
            } else {
                let _: Hash64 = borsh::from_slice(raw)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_state_v2::PalwBondKeyV2,
        palw_unified_carrier_and_eligibility_v1::schedule::{ExecPurpose, ScheduledSpend},
        tx::TransactionOutpoint,
    };

    #[test]
    fn restored_credit_follows_its_award_reservation_and_common_cursor() {
        let id = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(id(1), id(2)),
            None,
            Default::default(),
        );
        let (work, claim) = (id(3), id(4));
        let miner = PalwBondKeyV2(TransactionOutpoint::new(id(5), 0));
        let award = AwardReceipt {
            source: id(6),
            block: id(7),
            work,
            model: id(8),
            reservation: id(9),
            miner,
            coinbase: 100,
            purchase: 70,
            lp_cash: 20,
            panel: 5,
            bft: 5,
            bft_authority: id(10),
            bft_paid: false,
            deadline: 10,
            market_terminal: None,
            unallocated_cash: 0,
            gross_atoms: 0,
            lp_atoms: 0,
            miner_atoms: 0,
        };
        route.aux.insert(
            (TABLE, row(b'r', claim.as_byte_slice())),
            borsh::to_vec(&award).unwrap(),
        );
        route.aux.insert(
            (TABLE, row(b'w', work.as_byte_slice())),
            borsh::to_vec(&claim).unwrap(),
        );
        check_snapshot(&route).unwrap(); // historical award without an issued credit
        let issued = (TABLE, row(b'e', work.as_byte_slice()));
        route
            .aux
            .insert(issued.clone(), borsh::to_vec(&13u64).unwrap());
        check_snapshot(&route).unwrap();
        let freeze = ScheduleFreeze {
            network: id(1),
            carrier_network: [1; 32],
            policy_generation: 0,
            generation: 2,
            round: 1,
            roster: id(12),
            purpose_domain: id(13),
            credit_set: id(14),
            reservation: id(15),
            allocation_policy: id(16),
            first_slot: 7,
            end_slot_exclusive: 9,
        };
        let hold = CreditHold {
            freeze: freeze.clone(),
            freeze_block: id(17),
            purpose: ExecPurpose::Slice,
        };
        let lock = (
            TABLE,
            [
                LOCK,
                work.as_byte_slice(),
                freeze.reservation.as_byte_slice(),
            ]
            .concat(),
        );
        let sealed = (
            TABLE,
            [ROUND_FREEZE, &2u64.to_be_bytes(), &1u64.to_be_bytes()].concat(),
        );
        let held = (TABLE, super::super::key(HELD, work));
        let spent = (TABLE, super::super::key(USED, work));
        let cursor = (TABLE, CURSOR.to_vec());
        route
            .aux
            .insert(cursor.clone(), borsh::to_vec(&6u64).unwrap());
        route
            .aux
            .insert(sealed, borsh::to_vec(&(hold.freeze_block, freeze)).unwrap());
        route
            .aux
            .insert(held.clone(), borsh::to_vec(&hold).unwrap());
        assert!(check_snapshot(&route).is_err()); // missing freeze lock
        route
            .aux
            .insert(lock, borsh::to_vec(&hold.freeze_block).unwrap());
        check_snapshot(&route).unwrap();
        route.aux.remove(&held);
        check_snapshot(&route).unwrap(); // released: lock and freeze retained
        let spent_row = ConsumedCredit {
            accepting: id(18),
            carrier: id(19),
            certificate_block: id(20),
            certificate_id: id(21),
            spend: ScheduledSpend {
                work,
                producer: miner,
                slot: 8,
                schedule_id: id(22),
                signed_anchor: id(23),
                signed_round: 3,
                permit_index: 0,
                header: [0; 32],
                purpose: hold.purpose,
            },
            reservation: hold,
        };
        route.aux.insert(spent.clone(), borsh::to_vec(&spent_row).unwrap());
        assert!(check_snapshot(&route).is_err()); // consumption is ahead of selected cursor
        route.aux.insert(cursor, borsh::to_vec(&12u64).unwrap());
        check_snapshot(&route).unwrap(); // later heartbeat advanced the cursor
        let mut self_settled = spent_row.clone();
        self_settled.accepting = self_settled.carrier;
        route.aux.insert(spent.clone(), borsh::to_vec(&self_settled).unwrap());
        assert!(check_snapshot(&route).is_err()); // no distinct covering anchor for this slice
        let mut premature = spent_row.clone();
        premature.certificate_block = premature.reservation.freeze_block;
        route.aux.insert(spent.clone(), borsh::to_vec(&premature).unwrap());
        assert!(check_snapshot(&route).is_err()); // publication cannot be its own freeze
        route.aux.insert(spent, borsh::to_vec(&spent_row).unwrap());
        let void = (TABLE, super::super::key(VOID, work));
        route
            .aux
            .insert(void.clone(), borsh::to_vec(&id(24)).unwrap());
        assert!(check_snapshot(&route).is_err());
        route.aux.remove(&void);
        route.aux.remove(&issued);
        assert!(check_snapshot(&route).is_err());
    }
}
