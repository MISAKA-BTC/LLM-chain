//! Read the same role contracts and signer positions that the original
//! Court used to debit collateral. No independent source of spending rights.
use super::*;
use crate::{
    palw_bmr1::CourtSplit,
    palw_state_v2::bmr1::qf1::{self, RecoveryReceipt},
};
use court::settlement::{Asset, Collection, Receipt};

pub(super) mod debits;
pub(super) mod distribution;
pub(super) mod release;

fn project(
    offence: Hash64,
    owner: Hash64,
    claim: Hash64,
    decision: Observed,
    filing: (Hash64, Hash64, u64),
    r: RecoveryReceipt,
) -> io::Result<Collection> {
    // The native QF1 and GC2 position collectors make a single debit per
    // offence. In particular, unrelated signers never share rounding dust.
    let assigned = CourtSplit::Finder40.reserve(u128::from(r.principal_debit));
    let reserved = r.remaining_reserve().ok_or_else(invalid)?;
    if r.claim != claim
        || r.decision != decision.block
        || r.case != filing.1
        || (r.evidence, r.evidence_case, r.filing_daa) != filing
        || r.filing_daa > decision.daa
        || r.cap == 0
        || assigned != u128::from(r.finder_reserve)
    {
        return Err(invalid());
    }
    Ok(Collection {
        offence,
        owner,
        funding: r.funding,
        lot: r.lot,
        sequence: r.opening_sequence,
        cap: r.cap,
        debit: r.principal_debit,
        initial_burn: r.initial_burn,
        reserved,
        awarded: r.awarded,
        beneficiary: r.finder_output,
        terminal_burn: r.terminal_burn,
    })
}

// For a P2 signer the selected vote binds both the native lot and the
// resource slot. The original holder can release a fully debited position
// too. A zero remaining amount alone cannot establish that transition.
fn position_balance(
    route: &Route,
    released: bool,
    slot: Hash64,
    model: Hash64,
    operator: Hash64,
    r: &RecoveryReceipt,
) -> io::Result<()> {
    use crate::{
        palw_bmr1::{Lot, Purpose, Source, duty_pointer},
        palw_state_v2::bmr1::{self, Duty},
    };
    let id = (r.funding, r.lot);
    let lot: Lot = route.aux_row(TABLE, &bmr1::lot_key(r.funding, r.lot)).ok_or_else(invalid)?;
    let source: Source = route.aux_row(TABLE, &bmr1::source_key(r.funding)).ok_or_else(invalid)?;
    // The original reserve starts at sequence zero. The only Gate C
    // writes after enrollment are a nonzero debit and the final release.
    let sequence = u64::from(r.principal_debit != 0) + u64::from(released);
    let remainder = r.cap.checked_sub(r.principal_debit).ok_or_else(invalid)?;
    let expected = if released { 0 } else { remainder };
    if (lot.funding, lot.index) != id
        || r.lot == 0
        || r.lot > source.sequence
        || source.funding != r.funding
        || source.owner != operator
        || lot.model != model
        || lot.owner != operator
        || lot.purpose != Purpose::GateC
        || lot.liability_until.is_some()
        || lot.held == released
        || r.opening_sequence != 0
        || lot.sequence != sequence
        || lot.remaining != expected
        || source.reserved < lot.remaining
    {
        return Err(invalid());
    }
    let k = (TABLE, Duty::Gc2GateC.key(slot, r.funding));
    let owner = route.duty_lot_owners.get(&id);
    let raw = route.aux.get(&k);
    if released {
        if raw.is_some() || owner.is_some() {
            return Err(invalid());
        }
    } else if duty_pointer(&k.1, raw.ok_or_else(invalid)?)? != (id, *owner.ok_or_else(invalid)?) {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn read_selected(route: &Route, row: &Selected, state: Option<&State>) -> io::Result<Vec<Collection>> {
    selected_debits(route, row, state, None).map(|(all, _)| all)
}

// Preserve append_court_debits' panel and local position order. Only the
// suffix belongs to P2. A QF1 recovery (including a transferred G14 duty)
// can never reduce the amount to release from a Gate C position.
pub(super) fn selected_debits(
    route: &Route,
    row: &Selected,
    state: Option<&State>,
    mut sweep: Option<&[Entry]>,
) -> io::Result<(Vec<Collection>, usize)> {
    let Some((decision, ruling)) = row.adverse else { return Ok((Vec::new(), 0)) };
    let claim = row.claim;
    let (_, payer) = ruling.filing.funding.ok_or_else(invalid)?;
    let filing = qf1::filing_from_route(route, claim)?;
    let (_, submitted) = qf1::split_filing_keys(claim, filing.0, payer);
    if filing.1 != ruling.case
        || ruling.filing.transaction == Hash64::default()
        || ruling.decision != decision.block
        || route.aux_row::<bool>(TABLE, &submitted) != Some(true)
        || qf1::split_from_route(route, claim)? != CourtSplit::Finder40
    {
        return Err(invalid());
    }
    let mut native = qf1::first_court_debits(route, claim, row.original.block, decision.daa)?;
    let p2_start = native.len();
    // Only a pre-existing C1 carries P2 signer liabilities. There is no
    // synthetic group of signers for an earlier, successful refutation.
    let archive = panel::has_recovery_archive(route, claim)?;
    if archive != row.certificate.is_some() {
        return Err(invalid());
    }
    if archive {
        let released = route.aux.contains_key(&(TABLE, key(ARCHIVE, row.reservation)));
        panel::append_court_debits(route, claim, &mut native, |slot, model, operator, debit| {
            if let Some(rows) = sweep.as_mut() {
                release::signed_pointer(rows, slot, debit)?;
            }
            position_balance(route, released, slot, model, operator, debit)
        })?;
    }
    let mut seen = BTreeSet::new();
    let mut lots = BTreeSet::new();
    let mut out = Vec::with_capacity(native.len());
    for (id, owner, receipt) in native {
        let item = project(id, owner, claim, decision, filing, receipt)?;
        if !seen.insert(id) || !lots.insert((item.funding, item.lot)) {
            return Err(invalid());
        }
        if let Some(state) = state {
            qf1::check_court_debit(state, id, owner, decision.daa, &receipt, item.reserved).map_err(|_| invalid())?;
        }
        out.push(item);
    }
    Ok((out, p2_start))
}

impl State {
    /// None denotes a non-V3 claim. An empty list is not evidence of an
    /// unencumbered bond, and a consumed offence never confers a second debit.
    pub fn gc2_court_collections_v3(&self, claim: Hash64) -> io::Result<Option<Vec<Collection>>> {
        let Some(row) = self.gc2_selected_court_v3(claim)? else { return Ok(None) };
        read_selected(self.kernel_route.as_ref().ok_or_else(invalid)?, &row, Some(self)).map(Some)
    }
}

/// A projection is a cross-check, never a way to assign a lot to a signed
/// funding ID. The external reader still has to authenticate that binding.
pub(super) fn check_batch(actual: &[Collection], receipts: &[Receipt]) -> io::Result<()> {
    let mut expected: BTreeMap<_, _> = actual.iter().filter(|r| r.debit > 0).map(|r| (r.offence, r)).collect();
    for r in receipts {
        let p = r.prior;
        let Some(id) = p.recovery else {
            if p.collected != 0 || p.prior_collected != 0 || p.prior_prover != 0 {
                return Err(invalid());
            }
            continue;
        };
        let native = expected.remove(&id).ok_or_else(invalid)?;
        if r.source.asset != Asset::Bond
            || r.source.owner != native.owner
            || r.source.cap != native.cap
            || p.prior_collected != 0
            || p.prior_prover != 0
            || p.collected != native.debit
            || r.result.burn != native.initial_burn
            || r.result.prover.checked_add(native.initial_burn) != Some(native.debit)
        {
            return Err(invalid());
        }
    }
    if !expected.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    use court::settlement::{Prior, Source};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    pub(super) fn debit() -> RecoveryReceipt {
        RecoveryReceipt {
            claim: h(1),
            decision: h(2),
            case: h(3),
            evidence_case: h(3),
            evidence: h(4),
            funding: PalwBondKeyV2(TransactionOutpoint::new(h(5), 0)),
            lot: 8,
            opening_sequence: 1,
            cap: 90,
            principal_debit: 13,
            finder_reserve: 5,
            initial_burn: 8,
            filing_daa: 44,
            finder_output: None,
            awarded: 0,
            terminal_burn: 0,
        }
    }

    pub(super) fn observed(r: RecoveryReceipt) -> io::Result<Collection> {
        project(h(6), h(7), h(1), Observed { block: h(2), daa: 44, ms: 500 }, (h(4), h(3), 44), r)
    }

    #[test]
    fn selected_p2_slot_keeps_its_exact_lot_until_the_separate_pool_release() {
        use crate::{
            palw_bmr1::{Lot, Purpose, Source as Funding},
            palw_kernel_route_v1::palw_kernel_route_policy_v1,
            palw_state_v2::bmr1::{self, Duty},
        };

        let (slot, model, operator) = (h(51), h(52), h(53));
        for charged in [0, 13, 90] {
            let r = RecoveryReceipt { opening_sequence: 0, principal_debit: charged, ..debit() };
            let mut route = Route::new(palw_kernel_route_policy_v1(h(61), h(62)), None, Default::default());
            let id = (r.funding, r.lot);
            let role = (TABLE, Duty::Gc2GateC.key(slot, r.funding));
            let key = (TABLE, bmr1::lot_key(r.funding, r.lot));
            let src = (TABLE, bmr1::source_key(r.funding));
            let held = Lot {
                funding: r.funding,
                owner: operator,
                index: r.lot,
                model,
                purpose: Purpose::GateC,
                remaining: r.cap - charged,
                sequence: u64::from(charged != 0),
                held: true,
                liability_until: None,
            };
            let capital = Funding { funding: r.funding, owner: operator, reserved: held.remaining + 7, sequence: r.lot + 1 };
            let raw = borsh::to_vec(&id).unwrap();
            route.update_bmr1_indexes(&role, Some(&raw)).unwrap();
            route.aux.insert(role.clone(), raw);
            route.aux.insert(key.clone(), borsh::to_vec(&held).unwrap());
            route.aux.insert(src.clone(), borsh::to_vec(&capital).unwrap());
            let check = |route: &Route, released| position_balance(route, released, slot, model, operator, &r);
            check(&route, false).unwrap();
            assert!(check(&route, true).is_err());
            assert!(position_balance(&route, false, h(88), model, operator, &r).is_err());
            assert!(position_balance(&route, false, slot, h(89), operator, &r).is_err());
            let altered = Lot { remaining: held.remaining + 1, ..held };
            route.aux.insert(key.clone(), borsh::to_vec(&altered).unwrap());
            assert!(check(&route, false).is_err());
            route.aux.insert(key.clone(), borsh::to_vec(&held).unwrap());

            let before = route.clone();
            let (rest, closed) = if held.remaining == 0 {
                (capital, Lot { held: false, sequence: held.sequence + 1, ..held })
            } else {
                capital.end_native_hold(held).unwrap()
            };
            assert_eq!(rest.reserved, 7);
            route.aux.insert(key.clone(), borsh::to_vec(&closed).unwrap());
            route.aux.insert(src, borsh::to_vec(&rest).unwrap());
            assert!(check(&route, true).is_err());
            route.update_bmr1_indexes(&role, None).unwrap();
            route.aux.remove(&role);
            check(&route, true).unwrap();
            assert!(check(&route, false).is_err());
            check(&before, false).unwrap();
            for stale in [Lot { sequence: held.sequence, ..closed }, Lot { remaining: 1, ..closed }] {
                route.aux.insert(key.clone(), borsh::to_vec(&stale).unwrap());
                assert!(check(&route, true).is_err());
            }
        }
    }

    #[test]
    fn lot_reserve_is_exclusive_before_and_after_the_selected_distribution() {
        let r = debit();
        assert_eq!(r.remaining_reserve(), Some(5));
        for corrupt in [
            RecoveryReceipt { cap: 12, ..r },
            RecoveryReceipt { initial_burn: 7, ..r },
            RecoveryReceipt { principal_debit: u64::MAX, cap: u64::MAX, initial_burn: u64::MAX, ..r },
            RecoveryReceipt { finder_output: Some(h(8)), awarded: 2, terminal_burn: 3, ..r },
            RecoveryReceipt { finder_output: Some(h(8)), awarded: 4, ..r },
            RecoveryReceipt { terminal_burn: 6, ..r },
        ] {
            assert_eq!(corrupt.remaining_reserve(), None);
        }
        let empty = RecoveryReceipt { principal_debit: 0, initial_burn: 0, finder_reserve: 0, ..r };
        assert_eq!(empty.remaining_reserve(), Some(0));
        let awarded = RecoveryReceipt { finder_output: Some(h(8)), awarded: 5, ..r };
        assert_eq!(awarded.remaining_reserve(), Some(0));
        assert_eq!(RecoveryReceipt { terminal_burn: 5, ..awarded }.remaining_reserve(), None);
        assert_eq!(RecoveryReceipt { terminal_burn: 5, ..r }.remaining_reserve(), Some(0));
    }

    #[test]
    fn original_offence_binds_partial_collection_to_its_filing_and_separates_pending_and_burn() {
        let r = debit();
        let old = observed(r).unwrap();
        assert_eq!((old.debit, old.reserved, old.awarded, old.initial_burn), (13, 5, 0, 8));
        let restored = borsh::from_slice::<RecoveryReceipt>(&borsh::to_vec(&r).unwrap()).unwrap();
        let paid = observed(RecoveryReceipt { awarded: 5, finder_output: Some(h(9)), ..restored }).unwrap();
        let burned = observed(RecoveryReceipt { terminal_burn: 5, ..restored }).unwrap();
        assert_eq!((paid.reserved, paid.awarded, paid.terminal_burn), (0, 5, 0));
        assert_eq!((burned.reserved, burned.awarded, burned.initial_burn + burned.terminal_burn), (0, 0, 13));
        assert_eq!(observed(restored).unwrap(), old);
        for other in [
            RecoveryReceipt { decision: h(23), ..r },
            RecoveryReceipt { case: h(21), ..r },
            RecoveryReceipt { evidence: h(22), ..r },
            RecoveryReceipt { filing_daa: 45, ..r },
            RecoveryReceipt { finder_reserve: 6, initial_burn: 7, ..r },
            RecoveryReceipt { awarded: 5, ..r },
            RecoveryReceipt { terminal_burn: 4, ..r },
        ] {
            assert!(observed(other).is_err());
        }
    }

    #[test]
    fn an_omitted_reused_or_foreign_debit_cannot_close_a_bond_batch() {
        let c = observed(debit()).unwrap();
        let source = Source {
            id: h(10),
            owner: c.owner,
            currency: h(11),
            asset: Asset::Bond,
            opening: 90,
            recipient: h(12),
            refund: h(13),
            burn: h(14),
            cap: c.cap,
        };
        let prior = Prior { recovery: Some(c.offence), collected: 13, other_obligations: 2, ..Default::default() };
        let s = court::Scope {
            network: h(1),
            genesis: h(2),
            profile: h(3),
            job: h(4),
            contract: h(5),
            rules: h(6),
            input: h(7),
            manifest: h(8),
            violations: h(9),
            verifier: h(10),
            reservation: h(11),
            funding: h(12),
            suppliers: h(13),
            failure_plan: h(14),
        };
        let receipt = Receipt {
            scope: s,
            claim: h(1),
            case: h(3),
            generation: 1,
            position: court::Position { block: h(7), group: 1, order: 2, ms: 600 },
            terminal: Failure::NotCertified,
            source,
            prior,
            result: source.close(prior).unwrap(),
            id: h(42),
        };
        check_batch(&[c], std::slice::from_ref(&receipt)).unwrap();
        // One ruling covers two independently funded lots. Each debit
        // consumes its own offence even when both owners are identical.
        let other = project(
            h(30),
            c.owner,
            receipt.claim,
            Observed { block: h(2), daa: 44, ms: 500 },
            (h(4), receipt.case, 44),
            RecoveryReceipt {
                funding: PalwBondKeyV2(TransactionOutpoint::new(h(31), 0)),
                lot: 9,
                principal_debit: 10,
                finder_reserve: 4,
                initial_burn: 6,
                ..debit()
            },
        )
        .unwrap();
        let second = Source { id: h(32), ..source };
        let previous = Prior { recovery: Some(other.offence), collected: other.debit, ..prior };
        let mut next = Receipt {
            id: h(43),
            source: second,
            prior: previous,
            result: second.close(previous).unwrap(),
            ..receipt.clone()
        };
        assert_eq!((receipt.result.released_principal, next.result.released_principal), (75, 78));
        check_batch(&[c, other], &[next.clone(), receipt.clone()]).unwrap();
        assert!(check_batch(&[c, other], std::slice::from_ref(&receipt)).is_err());
        next.prior.recovery = prior.recovery;
        assert!(check_batch(&[c, other], &[receipt.clone(), next]).is_err());

        assert!(check_batch(&[c], &[]).is_err());
        assert!(check_batch(&[c], &[receipt.clone(), receipt.clone()]).is_err());
        assert!(check_batch(&[c], &[Receipt { source: Source { owner: h(35), ..source }, ..receipt.clone() }]).is_err());
        assert!(check_batch(&[c], &[Receipt { prior: Prior { recovery: Some(h(39)), ..prior }, ..receipt }]).is_err());
    }
}
