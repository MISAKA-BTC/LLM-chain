//! An adopted P2 payout reader. Opening the acceptance records and both states is
//! bracketed by the same checked publication, including the GC2 archive.
use super::{ConsensusApi, Hash64, PalwChainStateV2, Params, bad};
use kaspa_consensus_core::{
    market_external_v2::{LockRow, PayoutPolicy, Prefix},
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_gc2::profile::HistoryLimits,
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_rpc_core::market_payout::{Query, Response, Snapshot};
use std::io::{self, ErrorKind};

pub(super) fn read<T>(
    api: &dyn ConsensusApi,
    tip: Hash64,
    block: Hash64,
    mut action: impl FnMut(&PalwChainStateV2) -> io::Result<T>,
) -> io::Result<T> {
    let mut result = None;
    api.palw_tb1_read_schedule_state(tip, block, &mut |state| {
        if result.is_some() || state.last_point().map(|p| p.block) != Some(block) {
            return Err(bad("invalid payout state owner"));
        }
        result = Some(action(state)?);
        Ok(())
    })?;
    result.ok_or_else(|| ErrorKind::WouldBlock.into())
}

pub(super) fn included(api: &dyn ConsensusApi, limits: HistoryLimits, block: Hash64, tx: Hash64) -> io::Result<bool> {
    included_at(api, limits, block, tx, None)
}

pub(super) use kaspa_consensus_core::palw_autonomous_income::credit::included_at;

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query) -> io::Result<Response> {
    let policy = params.market_external_payout_policy(daa).ok_or(ErrorKind::Unsupported)?;
    if !policy.matches(&q.request) {
        return Err(ErrorKind::InvalidInput.into());
    }
    match inspect(api, params, daa, q) {
        Ok(snapshot) => Ok(Response::Observed(snapshot)),
        Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(Response::Pending),
        Err(e) if e.kind() == ErrorKind::InvalidData => Ok(Response::SafetyStop),
        Err(e) => Err(e),
    }
}

// Check the publication even on a contradictory intermediate read. A
// concurrent change of generation must trigger a retry, not a permanent
// safety-stop in the signing journal based on mixed observations.
fn in_publication<T>(
    api: &dyn ConsensusApi,
    tip: Hash64,
    action: impl FnOnce(Hash64) -> io::Result<T>,
) -> io::Result<T> {
    let (generation, selected, confirmed) = api.market_lock_publication_v1()?;
    if selected != tip {
        return Err(ErrorKind::WouldBlock.into());
    }
    let result = action(confirmed);
    api.with_market_lock_publication_v1(generation, tip, confirmed, &mut || Ok(()))?;
    result
}

fn inspect(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query) -> io::Result<Snapshot> {
    in_publication(api, q.tip, |confirmed| inspect_at(api, params, daa, q, confirmed))
}

fn inspect_at(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query, confirmed: Hash64) -> io::Result<Snapshot> {
    let profile = params.isolated_gc2_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
    let policy = params.market_external_payout_policy(daa).ok_or(ErrorKind::Unsupported)?;
    let limits = profile.manifest().history;
    let tip = q.tip;
    let id = q.request.id()?;
    let points = q.funding.map(|f| f.point);
    let confirmed_daa = header_daa(api, confirmed)?;
    let (prefix, cut, protected, clear) = read(api, tip, confirmed, |s| {
        let cut = s.last_point().ok_or(ErrorKind::WouldBlock)?.daa_score;
        if cut != confirmed_daa || cut > daa {
            return Err(bad("payout prefix differs from its selected header"));
        }
        // The protected prefix can trail the selected Minimal adoption
        // even when the EXEC_TX schedule already names the policy.
        if cut < policy.activation_daa
            || kaspa_consensus_core::palw_state_v2::gc2_protocol_profile::MinimalContract::at(profile, cut).is_none()
        {
            return Err(ErrorKind::WouldBlock.into());
        }
        if params.market_external_payout_policy(cut) != Some(policy) {
            return Err(bad("protected prefix uses a different payout policy"));
        }
        s.check_gc2_configured_state(params)?;
        if s.gc2_consensus_fault_receipt(profile.id())?.is_some() {
            return Err(bad("GC2 SafetyFault at the protected payout prefix"));
        }
        let row = s.external_payout_lock(id)?;
        let mut clear = !s.external_payout_conflicts(&points)?;
        for p in &points {
            clear &= !s.external_payout_reserved(p)?;
        }
        if let Some(r) = row {
            clear &= !s.external_payout_conflicts(&[TransactionOutpoint::new(r.intent_tx, 0)])?;
        }
        Ok((Prefix { block: confirmed, root: s.state_root() }, cut, row, clear))
    })?;
    if let Some(old) = q.previous {
        if !api.palw_gc2_checked_ancestor_v1(old.block, confirmed)? {
            return Err(bad("payout protected history diverged"));
        }
        let (root, previous) = read(api, tip, old.block, |s| Ok((s.state_root(), s.external_payout_lock(id)?)))?;
        if root != old.root {
            return Err(bad("payout protected history diverged"));
        }
        check_protected_row(previous, protected)?;
    }
    if !api.palw_gc2_checked_ancestor_v1(confirmed, tip)? {
        return Err(bad("payout prefix detached"));
    }
    for f in q.funding {
        if !api.palw_gc2_checked_ancestor_v1(f.accepting_block, confirmed)?
            || !included(api, limits, f.accepting_block, f.point.transaction_id)?
        {
            return Err(ErrorKind::WouldBlock.into());
        }
    }
    let (row, available) = read(api, tip, tip, |s| {
        if s.last_point().map(|point| point.daa_score) != Some(daa) {
            return Err(bad("payout tip differs from its header"));
        }
        s.check_gc2_configured_state(params)?;
        if s.gc2_consensus_fault_receipt(profile.id())?.is_some() {
            return Err(bad("GC2 SafetyFault"));
        }
        let row = s.external_payout_lock(id)?;
        let mut available = clear && !s.external_payout_conflicts(&points)?;
        for p in &points {
            available &= !s.external_payout_reserved(p)?;
        }
        if let Some(r) = row {
            let escrow = TransactionOutpoint::new(r.intent_tx, 0);
            available &= !s.external_payout_conflicts(&[escrow])? && s.external_payout_reserved(&escrow)?;
        } else {
            available &= s.external_payout_available(&policy, &q.request)?;
        }
        Ok((row, available))
    })?;
    if let Some(r) = row {
        let lock_head = if protected.is_some() { confirmed } else { tip };
        check_funding(&q, &r)?;
        if r.request != q.request
            || r.daa != header_daa(api, r.block)?
            || params.market_external_payout_policy(r.daa) != Some(policy)
            || !api.palw_gc2_checked_ancestor_v1(r.block, lock_head)?
            || !included(api, limits, r.block, r.intent_tx)?
        {
            return Err(bad("missing payout lock acceptance"));
        }
        if let Some(p) = r.paid {
            // The recipient may already have spent the output. A protected
            // receipt must then be traceable to the actual accepting block,
            // not merely present somewhere in the local acceptance archive.
            let payment_head = if protected.and_then(|v| v.paid).is_some() { confirmed } else { tip };
            if protected.is_none()
                || p.daa != header_daa(api, p.block)?
                || params.market_external_payout_policy(p.daa) != Some(policy)
                || !api.palw_gc2_checked_ancestor_v1(r.block, p.prefix.block)?
                || !api.palw_gc2_checked_ancestor_v1(p.prefix.block, confirmed)?
                || !api.palw_gc2_checked_ancestor_v1(p.prefix.block, p.block)?
                || !api.palw_gc2_checked_ancestor_v1(p.block, payment_head)?
                || !included(api, limits, p.block, p.tx)?
            {
                return Err(bad("missing or detached payout acceptance"));
            }
            // Reopen the exact prefix signed for this payment. The current
            // confirmed ancestor may have advanced far beyond that point.
            let signed_daa = header_daa(api, p.prefix.block)?;
            if params.market_external_payout_policy(signed_daa) != Some(policy) {
                return Err(bad("signed prefix uses a different payout contract"));
            }
            read(api, tip, p.prefix.block, |state| {
                state.check_gc2_configured_state(params)?;
                if state.last_point().is_none_or(|at| at.daa_score != signed_daa)
                    || state.gc2_consensus_fault_receipt(profile.id())?.is_some()
                {
                    return Err(bad("invalid protected state for payment"));
                }
                check_signed_lock(&r, signed_daa, state.state_root(), state.external_payout_lock(id)?)
            })?;
        }
    }
    check_protected_row(protected, row)?;
    let mut snapshot = checked_snapshot(api, points, prefix, row, protected)?;
    check_outputs(&snapshot, &policy)?;
    snapshot.available = available && spendable(&snapshot, &q, &policy, cut, daa, params.coinbase_spend_maturity());
    Ok(snapshot)
}

fn header_daa(api: &dyn ConsensusApi, block: Hash64) -> io::Result<u64> {
    let header = api.get_header(block).map_err(super::other)?;
    if header.hash != block || super::hash(&header) != block {
        return Err(bad("payout header differs from selected block"));
    }
    Ok(header.daa_score)
}

// A caller can ask about the right request while supplying different fee
// outpoints. That is an input error, not evidence of a consensus fault.
fn check_funding(query: &Query, row: &LockRow) -> io::Result<()> {
    let points = query.funding.map(|f| f.point);
    if points[0] != TransactionOutpoint::new(row.source_tx, row.source_index)
        || points[1] != TransactionOutpoint::new(row.fee_tx, row.fee_index)
        || points[2] == TransactionOutpoint::new(row.intent_tx, 0)
        || row.paid.is_some_and(|p| points[2] != TransactionOutpoint::new(p.fee_tx, p.fee_index))
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok(())
}

fn check_signed_lock(paid: &LockRow, daa: u64, root: Hash64, original: Option<LockRow>) -> io::Result<()> {
    let payment = paid.paid.ok_or(ErrorKind::InvalidData)?;
    if payment.prefix.root != root
        || daa <= paid.daa || daa > payment.daa
        || original != Some(LockRow { paid: None, ..*paid })
    {
        return Err(bad("signed prefix does not contain the original unpaid lock"));
    }
    Ok(())
}

fn check_outputs(snapshot: &Snapshot, policy: &PayoutPolicy) -> io::Result<()> {
    let Some(row) = snapshot.row else { return Ok(()) };
    let matches = |entry: &UtxoEntry, key, daa| {
        !entry.is_coinbase && entry.block_daa_score == daa
            && u128::from(entry.amount) == row.request.amount
            && p2pkh_mldsa87_payload(&entry.script_public_key) == Some(key)
    };
    // An already spent recipient output is legitimate. Its original
    // acceptance and the signed, still-unpaid prefix were checked above.
    if snapshot.funding[..2].iter().any(Option::is_some)
        || snapshot.escrow.as_ref().is_some_and(|e| !matches(e, policy.escrow, row.daa))
        || row.paid.is_some_and(|p| snapshot.escrow.is_some()
            || snapshot.funding[2].is_some()
            || snapshot.recipient.as_ref().is_some_and(|e| !matches(e, policy.destination, p.daa)))
    {
        return Err(bad("live payout outputs conflict with the selected receipt"));
    }
    Ok(())
}

// Protected history may only advance from an unchanged lock to its
// payment. An already paid row includes the exact accepting block and DAA.
fn check_protected_row(previous: Option<LockRow>, current: Option<LockRow>) -> io::Result<()> {
    if let Some(original) = previous {
        let mut current = current.ok_or_else(|| bad("protected lock missing"))?;
        if original.paid.is_none() {
            current.paid = None;
        }
        if current != original {
            return Err(bad("protected payout row changed"));
        }
    }
    Ok(())
}

fn checked_snapshot(
    api: &dyn ConsensusApi,
    points: [TransactionOutpoint; 3],
    prefix: Prefix,
    row: Option<LockRow>,
    protected: Option<LockRow>,
) -> io::Result<Snapshot> {
    let [source, lock_fee, pay_fee] = points.map(|p| api.get_checked_virtual_utxo_entry_v1(p));
    let lookup = |tx| api.get_checked_virtual_utxo_entry_v1(TransactionOutpoint::new(tx, 0));
    Ok(Snapshot {
        prefix,
        row,
        lock_protected: protected.is_some(),
        payment_protected: protected.and_then(|r| r.paid).is_some(),
        funding: [source?, lock_fee?, pay_fee?],
        escrow: row.map(|r| lookup(r.intent_tx)).transpose()?.flatten(),
        recipient: row.and_then(|r| r.paid).map(|p| lookup(p.tx)).transpose()?.flatten(),
        available: false,
    })
}

// Acceptance of a deposit proves no current spendability. Before a lock,
// require all three live inputs. After protection the first two must have
// disappeared and only the original escrow and payout fee can be spent.
// A completed payment is observable but can never authorize another spend.
fn spendable(s: &Snapshot, q: &Query, policy: &PayoutPolicy, cut: u64, daa: u64, maturity: u64) -> bool {
    let ready = |entry: &UtxoEntry, key| {
        entry.amount > 0
            && entry.block_daa_score < cut
            && (!entry.is_coinbase || entry.block_daa_score.checked_add(maturity).is_some_and(|at| at <= daa))
            && p2pkh_mldsa87_payload(&entry.script_public_key) == Some(key)
    };
    let [source, lock_fee, pay_fee] = &s.funding;
    if s.payment_protected || s.recipient.is_some() || !pay_fee.as_ref().is_some_and(|e| ready(e, policy.escrow)) {
        return false;
    }
    match s.row {
        None => {
            !s.lock_protected
                && s.escrow.is_none()
                && source.as_ref().is_some_and(|e| ready(e, policy.owner) && u128::from(e.amount) == q.request.amount)
                && lock_fee.as_ref().is_some_and(|e| ready(e, policy.owner))
        }
        Some(row) => {
            s.lock_protected
                && row.paid.is_none()
                && row.request == q.request
                && q.funding[0].point == TransactionOutpoint::new(row.source_tx, row.source_index)
                && q.funding[1].point == TransactionOutpoint::new(row.fee_tx, row.fee_index)
                && q.funding[2].point != TransactionOutpoint::new(row.intent_tx, 0)
                && source.is_none()
                && lock_fee.is_none()
                && s.escrow.as_ref().is_some_and(|e| {
                    ready(e, policy.escrow) && !e.is_coinbase && e.block_daa_score == row.daa && u128::from(e.amount) == q.request.amount
                })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        config::params::{DEVNET_PARAMS, MAINNET_PARAMS, TESTNET_PARAMS},
        market_external_v2::Request,
    };
    use kaspa_rpc_core::market_payout::Funding;

    #[test]
    fn inconsistent_read_is_retried_if_the_publication_moved() {
        struct Reader(bool);
        impl ConsensusApi for Reader {
            fn market_lock_publication_v1(&self) -> io::Result<(u64, Hash64, Hash64)> {
                Ok((10, Hash64::from_u64_word(1), Hash64::from_u64_word(2)))
            }

            fn with_market_lock_publication_v1(
                &self,
                generation: u64,
                tip: Hash64,
                confirmed: Hash64,
                action: &mut dyn FnMut() -> io::Result<()>,
            ) -> io::Result<()> {
                assert_eq!((generation, tip, confirmed), self.market_lock_publication_v1()?);
                if self.0 {
                    return Err(ErrorKind::WouldBlock.into());
                }
                action()
            }
        }
        let tip = Hash64::from_u64_word(1);
        for (moved, kind) in [(true, ErrorKind::WouldBlock), (false, ErrorKind::InvalidData)] {
            let observed = in_publication(&Reader(moved), tip, |_| Err::<(), _>(bad("divergent protected lock")));
            assert_eq!(observed.unwrap_err().kind(), kind);
        }
        assert!(in_publication(&Reader(true), tip, |_| Ok(())).is_err());
        assert!(in_publication(&Reader(false), tip, |_| Ok(())).is_ok());
    }

    #[test]
    fn payout_uses_only_live_inputs_for_the_current_stage() {
        use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
        let h = Hash64::from_u64_word;
        let p = PayoutPolicy {
            network: h(1), genesis: h(2), tx_profile: h(3), activation_daa: 1, service: h(4),
            asset: h(5), destination: h(6), escrow: h(7), owner: h(8), max_amount: 100,
            max_lock_fee: 3, max_payout_fee: 4, max_pending: 1, max_rows: 1, max_bytes: 4096,
        };
        let funding = [1, 2, 3].map(|n| Funding { point: TransactionOutpoint::new(h(n), 0), accepting_block: h(4) });
        let request = Request {
            network: p.network, genesis: p.genesis, owner: p.owner, asset: p.asset, amount: 70, destination: p.destination,
            nonce: 0, source: Request::source_id(&funding[0].point), policy: p.id(),
        };
        let q = Query { tip: h(15), request, funding, previous: None };
        let owner = p2pkh_mldsa87_spk(&p.owner.as_bytes());
        let mut s = Snapshot {
            prefix: Prefix { block: h(10), root: h(11) }, row: None, lock_protected: false, payment_protected: false,
            funding: [
                Some(UtxoEntry::new(70, owner.clone(), 5, false)),
                Some(UtxoEntry::new(3, owner, 6, false)),
                Some(UtxoEntry::new(4, p.escrow_script(), 7, false)),
            ],
            escrow: None, recipient: None, available: true,
        };
        let ready = |s: &Snapshot| spendable(s, &q, &p, 10, 15, 9);
        assert!(ready(&s));
        for index in 0..3 {
            let mut spent = s.clone();
            spent.funding[index] = None;
            assert!(!ready(&spent));
        }
        let mut immature = s.clone();
        immature.funding[2].as_mut().unwrap().is_coinbase = true;
        assert!(!ready(&immature));
        let mut wrong = s.clone();
        wrong.funding[0].as_mut().unwrap().amount -= 1;
        assert!(!ready(&wrong));
        s.row = Some(LockRow {
            request, source_tx: h(1), source_index: 0, fee_tx: h(2), fee_index: 0, fee: 3, paid: None,
            intent_tx: h(9), block: h(8), daa: 8,
        });
        // Database failures must not act as proof that a previously
        // accepted input has disappeared, including after a restart.
        struct Reader(Option<Hash64>);
        impl ConsensusApi for Reader {
            fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                if self.0 == Some(point.transaction_id) {
                    return Err(io::Error::other("unreadable virtual UTXO"));
                }
                Ok(None)
            }
        }
        let points = funding.map(|f| f.point);
        let paid = Some(LockRow {
            paid: Some(kaspa_consensus_core::market_external_v2::Payment {
                tx: h(14), block: h(12), daa: 12, fee_tx: h(3), fee_index: 0, prefix: s.prefix, fee: 4,
            }),
            ..s.row.unwrap()
        });
        let receipt = paid.unwrap();
        check_funding(&q, &receipt).unwrap();
        for i in 0..3 {
            let mut wrong = q;
            wrong.funding[i].point.index += 1;
            assert_eq!(check_funding(&wrong, &receipt).unwrap_err().kind(), ErrorKind::InvalidInput);
        }
        check_signed_lock(&receipt, 10, s.prefix.root, s.row).unwrap();
        check_signed_lock(&receipt, 12, s.prefix.root, s.row).unwrap();
        for (height, root, original) in [(8, s.prefix.root, s.row), (13, s.prefix.root, s.row),
            (10, h(99), s.row), (10, s.prefix.root, paid), (10, s.prefix.root, None)] {
            assert!(check_signed_lock(&receipt, height, root, original).is_err());
        }
        let mut completed = Snapshot { row: paid, funding: [None, None, None], lock_protected: true,
            payment_protected: true, available: false, ..s.clone() };
        check_outputs(&completed, &p).unwrap();
        completed.recipient = Some(UtxoEntry::new(70, p2pkh_mldsa87_spk(&p.destination.as_bytes()), 12, false));
        check_outputs(&completed, &p).unwrap();
        for change in 0..6 {
            let mut inconsistent = completed.clone();
            let output = inconsistent.recipient.as_mut().unwrap();
            match change {
                0 => output.amount += 1,
                1 => output.script_public_key = p.escrow_script(),
                2 => output.block_daa_score += 1,
                3 => output.is_coinbase = true,
                4 => inconsistent.funding[2] = s.funding[2].clone(),
                _ => inconsistent.escrow = Some(UtxoEntry::new(70, p.escrow_script(), 8, false)),
            }
            assert!(check_outputs(&inconsistent, &p).is_err());
        }
        assert!(check_protected_row(s.row, paid).is_ok());
        assert!(check_protected_row(paid, paid).is_ok());
        assert!(check_protected_row(paid, None).is_err());
        assert!(check_protected_row(paid, s.row).is_err());
        let mut changed = paid;
        changed.as_mut().unwrap().paid.as_mut().unwrap().block = h(19);
        assert!(check_protected_row(paid, changed).is_err());
        let observe = |fail| checked_snapshot(&Reader(fail), points, s.prefix, paid, paid);
        assert!(observe(None).is_ok());
        for n in [1, 2, 3, 9, 14] {
            assert_eq!(observe(Some(h(n))).unwrap_err().kind(), ErrorKind::Other);
        }

        s.escrow = Some(UtxoEntry::new(70, p.escrow_script(), 8, false));
        s.lock_protected = true;
        assert!(!ready(&s));
        s.funding[0] = None;
        s.funding[1] = None;
        assert!(ready(&s));
        assert!(!ready(&Snapshot { escrow: None, ..s.clone() }));
        assert!(!ready(&Snapshot { lock_protected: false, ..s.clone() }));
        assert!(!ready(&Snapshot { payment_protected: true, ..s.clone() }));
        let mut replaced = s.clone();
        replaced.escrow.as_mut().unwrap().block_daa_score += 1;
        assert!(!ready(&replaced));
        s.funding[2] = None;
        assert!(!ready(&s));
    }

    #[test]
    fn unfenced_payout_query_cannot_read_native_funding_or_publication() {
        struct NoReads;
        impl ConsensusApi for NoReads {
            fn get_checked_virtual_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
                panic!("unfenced payment must never read UTXOs");
            }
        }
        let h = Hash64::from_u64_word;
        let funding = [1, 2, 3].map(|n| Funding { point: TransactionOutpoint::new(h(n), 0), accepting_block: h(4) });
        for params in [MAINNET_PARAMS, TESTNET_PARAMS, DEVNET_PARAMS] {
            let request = Request {
                network: kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                    params.net.to_string().as_bytes(),
                    Some(params.genesis.hash),
                ),
                genesis: params.genesis.hash,
                owner: h(6),
                asset: h(7),
                amount: 1,
                destination: h(8),
                nonce: 0,
                source: Request::source_id(&funding[0].point),
                policy: h(9),
            };
            let query = Query { tip: h(10), request, funding, previous: None };
            assert_eq!(Query::decode(&query.encode().unwrap()).unwrap(), query);
            assert_eq!(observe(&NoReads, &params, 100, query).unwrap_err().kind(), ErrorKind::Unsupported);
        }
    }
}
