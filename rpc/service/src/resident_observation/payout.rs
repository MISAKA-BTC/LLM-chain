//! A local paid-P2 reader. Opening the acceptance records and both states is
//! bracketed by the same checked publication, including the GC2 archive.
use super::{ConsensusApi, Hash64, PalwChainStateV2, Params, bad};
use kaspa_consensus_core::{market_external_v2::Prefix, palw_gc2::profile::HistoryLimits, tx::TransactionOutpoint};
use kaspa_rpc_core::market_payout::{Query, Response, Snapshot};
use std::io::{self, ErrorKind};

fn read<T>(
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

fn included(api: &dyn ConsensusApi, limits: HistoryLimits, block: Hash64, tx: Hash64) -> io::Result<bool> {
    let mut answer = None;
    api.palw_with_gc2_acceptance_v1(block, limits, &mut |groups| {
        if answer.is_some() || groups.len() > limits.max_merge_groups as usize {
            return Err(bad("payout acceptance group bound"));
        }
        let mut n = 0usize;
        let mut found = false;
        for group in groups {
            n = n.checked_add(group.accepted_transactions.len()).ok_or(ErrorKind::InvalidData)?;
            if n > limits.max_accepted_transactions as usize {
                return Err(bad("payout acceptance transaction bound"));
            }
            for item in &group.accepted_transactions {
                if item.transaction_id == tx && std::mem::replace(&mut found, true) {
                    return Err(bad("duplicate accepted payout transaction"));
                }
            }
        }
        answer = Some(found);
        Ok(())
    })?;
    answer.ok_or_else(|| ErrorKind::WouldBlock.into())
}

pub(super) fn observe(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query) -> io::Result<Response> {
    if !params.is_paid_devnet() {
        return Err(ErrorKind::Unsupported.into());
    }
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

fn inspect(api: &dyn ConsensusApi, params: &Params, daa: u64, q: Query) -> io::Result<Snapshot> {
    let profile = params.isolated_gc2_profile_at(daa).ok_or(ErrorKind::Unsupported)?;
    let policy = params.market_external_payout_policy(daa).ok_or(ErrorKind::Unsupported)?;
    let limits = profile.manifest().history;
    let (generation, tip, confirmed) = api.market_lock_publication_v1()?;
    if tip != q.tip {
        return Err(ErrorKind::WouldBlock.into());
    }
    let id = q.request.id()?;
    let points = q.funding.map(|f| f.point);
    let (prefix, cut, protected, clear) = read(api, tip, confirmed, |s| {
        let cut = s.last_point().ok_or(ErrorKind::WouldBlock)?.daa_score;
        if cut < policy.activation_daa {
            return Err(ErrorKind::WouldBlock.into());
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
        if !api.palw_gc2_checked_ancestor_v1(old.block, confirmed)? || read(api, tip, old.block, |s| Ok(s.state_root()))? != old.root {
            return Err(bad("payout protected history diverged"));
        }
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
    let (row, mut available) = read(api, tip, tip, |s| {
        s.check_gc2_protocol_profile(Some(profile))?;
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
        if r.request != q.request || !included(api, limits, r.block, r.intent_tx)? {
            return Err(bad("missing payout lock acceptance"));
        }
        if let Some(p) = r.paid {
            if !included(api, limits, p.block, p.tx)? {
                return Err(bad("missing payout acceptance"));
            }
        }
    }
    if let Some(original) = protected {
        let mut current = row.ok_or_else(|| bad("protected lock missing"))?;
        if original.paid.is_none() {
            current.paid = None;
        }
        if current != original {
            return Err(bad("protected payout row changed"));
        }
    }
    let funding = points.map(|p| api.get_virtual_utxo_entry(p));
    let escrow = row.and_then(|r| api.get_virtual_utxo_entry(TransactionOutpoint::new(r.intent_tx, 0)));
    let recipient = row.and_then(|r| r.paid).and_then(|p| api.get_virtual_utxo_entry(TransactionOutpoint::new(p.tx, 0)));
    for entry in funding.iter().flatten().chain(&escrow) {
        available &= entry.block_daa_score < cut
            && (!entry.is_coinbase || entry.block_daa_score.checked_add(params.coinbase_spend_maturity()).is_some_and(|d| d <= daa));
    }
    api.with_market_lock_publication_v1(generation, tip, confirmed, &mut || Ok(()))?;
    Ok(Snapshot {
        prefix,
        row,
        lock_protected: protected.is_some(),
        payment_protected: protected.and_then(|r| r.paid).is_some(),
        funding,
        escrow,
        recipient,
        available,
    })
}
