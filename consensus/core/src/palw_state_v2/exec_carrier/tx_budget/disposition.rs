//! A released TX child is void, not a fresh credit. Legacy single-credit
//! schedules may legitimately retain multiple locks or release without VOID.
use super::*;

fn id(raw: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(raw.try_into().map_err(|_| invalid())?))
}

fn check_lock(route: &PalwKernelRouteStateV1, work: Hash64, b: Budget, prior: Option<&CreditHold>) -> io::Result<()> {
    let prefix = key(LOCK, work);
    let mut rows = route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix));
    let ((_, k), raw) = rows.next().ok_or_else(invalid)?;
    let (block, generation, round, purpose): FreezeLock = borsh::from_slice(raw)?;
    let round_key = [ROUND_FREEZE, &generation.to_be_bytes(), &round.to_be_bytes()].concat();
    let (anchor, freeze, _) = super::super::restore::decode_seal(route.aux.get(&(TABLE, round_key)).ok_or_else(invalid)?)?;
    if rows.next().is_some()
        || purpose != ExecPurpose::Transactions
        || block != anchor
        || freeze.reservation != id(&k[prefix.len()..])?
        || (generation, round) != (freeze.generation, freeze.round)
        || freeze.allocation_policy != b.allocation
        || freeze.purpose_domain != b.profile
        || prior.is_some_and(|h| h.freeze_block != block || h.purpose != purpose || h.freeze != freeze)
    {
        return Err(invalid());
    }
    let present = |prefix| route.aux.contains_key(&(TABLE, key(prefix, work)));
    if [HELD, USED, VOID].into_iter().filter(|p| present(*p)).count() != 1 {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn check_restored(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    // The generic snapshot validator already requires a lock for HELD and
    // USED. Check the converse, and forbid a free-standing child cancellation.
    for prefix in [LOCK, VOID] {
        for ((t, k), _) in route.aux.range((TABLE, prefix.to_vec())..) {
            if *t != TABLE || !k.starts_with(prefix) {
                break;
            }
            let work = id(k[prefix.len()..].get(..64).ok_or_else(invalid)?)?;
            if let Some(b) = child(route, work) {
                check_lock(route, work, b, None)?;
            }
        }
    }
    Ok(())
}

pub(super) fn check_replayed(
    route: &PalwKernelRouteStateV1,
    delta: &PalwStateDeltaV2,
    mut eligible_mask: impl FnMut(&Budget) -> io::Result<u64>,
) -> io::Result<()> {
    // Both directions check the original forward journal on its child.
    // Bound work by touched children, never scan the inventory on each block.
    let mut pending = None;
    let mut previous = None;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        let Some(prefix) = [LOCK, HELD, USED, VOID].into_iter().find(|p| k.starts_with(p)) else { continue };
        let suffix = &k[prefix.len()..];
        let work = id(suffix.get(..64).ok_or_else(invalid)?)?;
        let Some(b) = child(route, work) else { continue };
        if suffix.len() != (if prefix == LOCK { 128 } else { 64 }) {
            return Err(invalid());
        }
        // Recheck admission on the original branch. Releasing a missed hold
        // to VOID remains mandatory even after the issuer stops or expires.
        if prefix == LOCK || prefix == USED {
            if !(b.issued..=b.expiry).contains(&delta.point.daa_score) {
                return Err(invalid());
            }
            let budget_id = permit_budget_id(work);
            let mask = match previous {
                Some((id, mask)) if id == budget_id => mask,
                _ => {
                    let mask = eligible_mask(&b)?;
                    previous = Some((budget_id, mask));
                    mask
                }
            };
            if prefix == USED {
                let used: ConsumedCredit = borsh::from_slice(new.as_deref().ok_or_else(invalid)?)?;
                if used.spend.work != work
                    || used.spend.purpose != ExecPurpose::Transactions
                    || used.spend.producer != b.miner
                    || mask & (1u64 << (used.spend.slot % 64)) == 0
                {
                    return Err(invalid());
                }
            }
        }
        match (prefix, old.as_deref(), new.as_deref()) {
            (LOCK, None, Some(raw)) if pending.is_none() => {
                let (block, _, _, purpose): FreezeLock = borsh::from_slice(raw)?;
                if block != delta.point.block || purpose != ExecPurpose::Transactions {
                    return Err(invalid());
                }
                pending = Some((work, Some(id(&suffix[64..])?)));
            }
            (HELD, None, Some(raw)) => {
                let hold: CreditHold = borsh::from_slice(raw)?;
                if pending.take() != Some((work, Some(hold.freeze.reservation)))
                    || hold.freeze_block != delta.point.block
                    || route.aux.get(&(TABLE, k.clone())) != new.as_ref()
                {
                    return Err(invalid());
                }
                check_lock(route, work, b, Some(&hold))?;
            }
            (HELD, Some(raw), None) if pending.is_none() => {
                check_lock(route, work, b, Some(&borsh::from_slice(raw)?))?;
                pending = Some((work, None));
            }
            (USED | VOID, None, Some(raw)) => {
                // check_debits independently authenticates the consumed hold
                // and the carrier cursor. A void names its own closing block.
                if pending.take() != Some((work, None))
                    || (prefix == VOID && id(raw)? != delta.point.block)
                    || route.aux.get(&(TABLE, k.clone())) != new.as_ref()
                {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    if pending.is_some() {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_kernel_route_v1::palw_kernel_route_policy_v1,
        palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id, tx::TransactionOutpoint,
    };

    fn h(x: u64) -> Hash64 {
        Hash64::from_u64_word(x)
    }

    fn fixture() -> (PalwKernelRouteStateV1, Hash64, CreditHold) {
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let allocation = tx_policy_id(600, true).unwrap();
        let source = permit_budget_id(h(12));
        let b = Budget {
            claim: h(3),
            final_id: h(4),
            model: h(5),
            miner: PalwBondKeyV2(TransactionOutpoint::new(h(6), 0)),
            profile: h(7),
            allocation,
            safety: 1,
            pause: 0,
            issued: 40,
            expiry: 760,
        };
        let work = permit_id(source, 599, allocation).unwrap();
        let hold = CreditHold {
            freeze: ScheduleFreeze {
                network: h(1),
                carrier_network: [7; 32],
                policy_generation: 1,
                generation: 4,
                round: 2,
                roster: h(8),
                purpose_domain: b.profile,
                credit_set: h(9),
                reservation: h(10),
                allocation_policy: allocation,
                first_slot: 40,
                end_slot_exclusive: 56,
            },
            freeze_block: h(11),
            purpose: ExecPurpose::Transactions,
        };
        let lock: FreezeLock = (hold.freeze_block, hold.freeze.generation, hold.freeze.round, hold.purpose);
        route.aux.insert((TABLE, row(source)), borsh::to_vec(&b).unwrap());
        route.aux.insert(
            (TABLE, [LOCK, work.as_byte_slice(), hold.freeze.reservation.as_byte_slice()].concat()),
            borsh::to_vec(&lock).unwrap(),
        );
        route.aux.insert((TABLE, hold.round_key()), borsh::to_vec(&(hold.freeze_block, hold.freeze.clone(), 4u8, h(14))).unwrap());
        route.aux.insert((TABLE, key(HELD, work)), borsh::to_vec(&hold).unwrap());
        (route, work, hold)
    }

    #[test]
    fn tx_hold_journal_binds_the_original_reservation_and_block() {
        let (route, work, hold) = fixture();
        let lock = [LOCK, work.as_byte_slice(), hold.freeze.reservation.as_byte_slice()].concat();
        let saved = |k: Vec<u8>| PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            new: Some(route.aux[&(TABLE, k.clone())].clone()),
            key: k,
            old: None,
        };
        let point = PalwBlockContextV2 { block: hold.freeze_block, daa_score: 41, blue_score: 50, subsidy: 0 };
        let mut delta = PalwStateDeltaV2 { point, entries: vec![saved(lock), saved(key(HELD, work))] };
        check_replayed(&route, &delta, |_| Ok(u64::MAX)).unwrap();
        assert!(check_replayed(&route, &delta, |_| Err(invalid())).is_err());
        for daa in [39, 40, 760, 761] {
            delta.point.daa_score = daa;
            assert_eq!(check_replayed(&route, &delta, |_| Ok(u64::MAX)).is_ok(), (40..=760).contains(&daa));
        }
        delta.point = point;
        delta.point.block = h(100);
        assert!(check_replayed(&route, &delta, |_| Ok(u64::MAX)).is_err());
        delta.point = point;
        delta.entries.pop();
        assert!(check_replayed(&route, &delta, |_| Ok(u64::MAX)).is_err());
    }

    #[test]
    fn tx_spend_journal_requires_live_owner_and_eligible_slot_through_last_daa() {
        let (mut route, work, hold) = fixture();
        let before = route.aux.remove(&(TABLE, key(HELD, work))).unwrap();
        let b = child(&route, work).unwrap();
        let point = PalwBlockContextV2 { block: h(20), daa_score: 760, blue_score: 765, subsidy: 0 };
        let mut used = ConsumedCredit {
            accepting: point.block,
            carrier: h(61),
            certificate_block: h(62),
            certificate_id: h(63),
            reservation: hold,
            spend: ScheduledSpend {
                work,
                producer: b.miner,
                slot: 41,
                schedule_id: h(65),
                signed_anchor: h(66),
                signed_round: 2,
                permit_index: 0,
                header: [0; 32],
                purpose: ExecPurpose::Transactions,
            },
        };
        let mut journal = |used: &ConsumedCredit, daa, mask: Option<u64>| {
            let raw = borsh::to_vec(used).unwrap();
            route.aux.insert((TABLE, key(USED, work)), raw.clone());
            let delta = PalwStateDeltaV2 {
                point: PalwBlockContextV2 { daa_score: daa, ..point },
                entries: vec![
                    PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: key(HELD, work), old: Some(before.clone()), new: None },
                    PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: key(USED, work), old: None, new: Some(raw) },
                ],
            };
            check_replayed(&route, &delta, |_| mask.ok_or_else(invalid))
        };
        let mask = Some(1u64 << 41);
        journal(&used, 760, mask).unwrap();
        assert!(journal(&used, 761, mask).is_err());
        assert!(journal(&used, 39, mask).is_err());
        assert!(journal(&used, 760, None).is_err());
        assert!(journal(&used, 760, Some(1u64 << 42)).is_err());
        used.spend.producer = PalwBondKeyV2(TransactionOutpoint::new(h(6), 1));
        assert!(journal(&used, 760, mask).is_err());
        used.spend.producer = b.miner;
        used.spend.work = permit_id(permit_budget_id(work), 598, b.allocation).unwrap();
        assert!(journal(&used, 760, mask).is_err());
    }

    #[test]
    fn missed_tx_child_must_remain_void_across_rounds_and_cold_restore() {
        let (mut route, work, _) = fixture();
        check_restored(&route).unwrap();
        route.aux.remove(&(TABLE, key(HELD, work)));
        assert!(check_restored(&route).is_err());
        route.aux.insert((TABLE, key(VOID, work)), borsh::to_vec(&h(15)).unwrap());
        check_restored(&route).unwrap();
        let extra = [LOCK, work.as_byte_slice(), h(90).as_byte_slice()].concat();
        route.aux.insert((TABLE, extra), borsh::to_vec(&(h(91), 5u64, 3u64, ExecPurpose::Transactions)).unwrap());
        assert!(check_restored(&route).is_err());
    }

    #[test]
    fn tx_release_journal_requires_the_exact_old_hold_and_accepting_block() {
        let (mut route, work, hold) = fixture();
        let before = route.aux.remove(&(TABLE, key(HELD, work))).unwrap();
        let point = PalwBlockContextV2 { block: h(20), daa_score: 55, blue_score: 65, subsidy: 0 };
        let void = borsh::to_vec(&point.block).unwrap();
        route.aux.insert((TABLE, key(VOID, work)), void.clone());
        let release =
            |before: Vec<u8>| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: key(HELD, work), old: Some(before), new: None };
        let mut delta = PalwStateDeltaV2 {
            point,
            entries: vec![
                release(before),
                PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: key(VOID, work), old: None, new: Some(void) },
            ],
        };
        check_replayed(&route, &delta, |_| Ok(u64::MAX)).unwrap();
        delta.point.daa_score = 761;
        check_replayed(&route, &delta, |_| unreachable!()).unwrap();
        delta.point = point;
        delta.point.block = h(21);
        assert!(check_replayed(&route, &delta, |_| Ok(u64::MAX)).is_err());
        delta.point = point;
        let mut other = hold;
        other.freeze.round += 1;
        delta.entries[0] = release(borsh::to_vec(&other).unwrap());
        assert!(check_replayed(&route, &delta, |_| Ok(u64::MAX)).is_err());
        delta.entries.remove(0);
        assert!(check_replayed(&route, &delta, |_| Ok(u64::MAX)).is_err());
    }

    #[test]
    fn last_tx_child_is_bound_to_the_budget_profile_even_after_release() {
        let (mut route, work, hold) = fixture();
        let b = child(&route, work).unwrap();
        let mut foreign = b;
        foreign.profile = h(999);
        route.aux.insert((TABLE, row(work)), borsh::to_vec(&foreign).unwrap());
        assert!(check_restored(&route).is_err());
        route.aux.insert((TABLE, row(work)), borsh::to_vec(&b).unwrap());
        let lock = [LOCK, work.as_byte_slice(), hold.freeze.reservation.as_byte_slice()].concat();
        route.aux.remove(&(TABLE, lock));
        route.aux.remove(&(TABLE, key(HELD, work)));
        route.aux.insert((TABLE, key(VOID, work)), borsh::to_vec(&h(15)).unwrap());
        assert!(check_restored(&route).is_err());
    }
}
