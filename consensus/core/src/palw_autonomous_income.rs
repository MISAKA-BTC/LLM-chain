//! Read-only proof of realized native service income. An award, POSITION,
//! retained custody, a pending queue entry and a wallet's own change are not
//! spendable income. The native reader checks the full path into one UTXO.
use crate::{Hash64, api::ConsensusApi, config::params::Params, tx::TransactionOutpoint};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use std::io;

pub const PAGE_ROWS: usize = 64;
pub const MAX_PROVENANCE_ROWS: usize = 4096;
pub const MAX_BUNDLE_EVENTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct ServiceIncomeEventV1 {
    pub claim: Hash64,
    pub work: Hash64,
    pub protocol_profile: Hash64,
    pub award: Hash64,
    pub original_funding: TransactionOutpoint,
    pub allocated_at: Hash64,
    pub allocated_daa: u64,
    pub recipient: Hash64,
    pub sompi: u64,
}

/// One native payout output is an indivisible provenance bundle. Consumers
/// reserve this outpoint once; they may not count each event as another coin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize, BorshDeserialize)]
pub struct NativeServiceIncomeV1 {
    pub genesis: Hash64,
    pub recipient: Hash64,
    pub allocation_block: Hash64,
    pub allocation_root: Hash64,
    pub payment_block: Hash64,
    pub outpoint: TransactionOutpoint,
    pub sompi: u64,
    pub utxo_daa: u64,
    pub events: Vec<ServiceIncomeEventV1>,
}
impl NativeServiceIncomeV1 {
    pub fn id(&self) -> io::Result<Hash64> {
        use sha3::{Digest, Sha3_512};
        Ok(Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/autonomous/native-service-income/v1")
                .chain_update(borsh::to_vec(self)?)
                .finalize()
                .into(),
        ))
    }

    pub fn check_bundle(&self) -> io::Result<()> {
        let mut claims = std::collections::BTreeSet::new();
        if self.events.is_empty()
            || self.events.len() > MAX_BUNDLE_EVENTS
            || self.sompi == 0
            || self.events.iter().any(|event| {
                event.allocated_at != self.allocation_block
                    || event.recipient != self.recipient
                    || event.sompi == 0
                    || !claims.insert(event.claim)
            })
            || self.events.iter().try_fold(0u64, |sum, event| sum.checked_add(event.sompi)) != Some(self.sompi)
        {
            return Err(bad("service income events do not exactly partition their one native output"));
        }
        Ok(())
    }
}

fn bad(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
fn stable(native: &(impl ConsensusApi + ?Sized), tip: Hash64) -> io::Result<u64> {
    let (status, good) = native.pruning_import_status().map_err(io::Error::other)?;
    if native.get_sink() != tip
        || native.is_consensus_in_transitional_ibd_state()
        || !good
        || status.active.is_some()
        || status.utxos_started
        || status.utxos_imported
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(status.epoch)
}

/// Bounded native discovery by existing custody key. A page cursor is only a
/// scheduling hint: every chosen output is authenticated afresh by read().
pub fn allocation_page(
    native: &(impl ConsensusApi + ?Sized),
    tip: Hash64,
    recipient: Hash64,
    after: Option<Hash64>,
) -> io::Result<(Vec<Hash64>, Option<Hash64>)> {
    let epoch = stable(native, tip)?;
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if result.is_some() {
            return Err(bad("income discovery repeated its selected snapshot"));
        }
        let (events, next) = state.moe3_deferred_service_page(recipient, after, PAGE_ROWS)?;
        let allocations =
            events.into_iter().map(|event| event.allocated_at).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        result = Some((allocations, next));
        Ok(())
    })?;
    if stable(native, tip)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    result.ok_or_else(|| io::ErrorKind::WouldBlock.into())
}

/// This first version admits the ordinary next-selected-block drain. If a
/// queue accumulated earlier or contains another kind of income, its output
/// needs a richer exact provenance bundle and is conservatively unavailable.
pub fn read(
    native: &(impl ConsensusApi + ?Sized),
    params: &Params,
    tip: Hash64,
    allocation: Hash64,
    recipient: Hash64,
) -> io::Result<Option<NativeServiceIncomeV1>> {
    read_origin(native, params, tip, allocation, recipient, true)
}

/// Reauthenticate an origin after its output was consumed. This grants no
/// spending authority; the caller separately proves the exact next spend.
pub fn recheck_spent_origin(
    native: &(impl ConsensusApi + ?Sized),
    params: &Params,
    tip: Hash64,
    expected: &NativeServiceIncomeV1,
) -> io::Result<bool> {
    Ok(read_origin(native, params, tip, expected.allocation_block, expected.recipient, false)?.as_ref() == Some(expected))
}

fn read_origin(
    native: &(impl ConsensusApi + ?Sized),
    params: &Params,
    tip: Hash64,
    allocation: Hash64,
    recipient: Hash64,
    require_unspent: bool,
) -> io::Result<Option<NativeServiceIncomeV1>> {
    let epoch = stable(native, tip)?;
    if allocation == Hash64::default()
        || recipient == Hash64::default()
        || !native.is_chain_ancestor_of(allocation, tip).map_err(io::Error::other)?
    {
        return Ok(None);
    }
    let path = native.get_virtual_chain_from_block(allocation, Some(1)).map_err(io::Error::other)?;
    if !path.removed.is_empty() {
        return Ok(None);
    }
    let Some(&payment) = path.added.first() else { return Ok(None) };
    if native.get_selected_parent_hash(payment).map_err(io::Error::other)? != allocation
        || !native.is_chain_ancestor_of(payment, tip).map_err(io::Error::other)?
    {
        return Ok(None);
    }

    let mut proven = None;
    native.palw_tb1_read_schedule_state(tip, allocation, &mut |state| {
        if proven.is_some() {
            return Err(bad("income proof repeated its selected source"));
        }
        let point = state.last_point().ok_or_else(|| bad("missing income allocation point"))?;
        if point.block != allocation {
            return Err(bad("income allocation state differs from selected source"));
        }
        let key = crate::palw_state_v2::palw_panel_payout_key_v1(&recipient);
        let Some((_, payout)) =
            state.pending_payouts_iter().take(crate::palw_state_v2::PALW_V2_MAX_PAYOUTS_PER_BLOCK).find(|(id, _)| **id == key)
        else {
            return Ok(());
        };
        if payout.payload != recipient || payout.amount == 0 {
            return Err(bad("invalid native service payout row"));
        }
        let profile = params
            .isolated_gc2_profile_at(point.daa_score)
            .ok_or_else(|| bad("service income lacks its adopted GC2 source profile"))?
            .id();
        let mut after = None;
        let mut examined = 0;
        let mut events = Vec::new();
        loop {
            let (page, next) = state.moe3_deferred_service_page(recipient, after, PAGE_ROWS)?;
            examined += PAGE_ROWS;
            for event in page.into_iter().filter(|event| event.allocated_at == allocation) {
                if event.protocol_profile != profile {
                    return Err(bad("income bundle mixes GC2 profiles"));
                }
                if events.len() == MAX_BUNDLE_EVENTS {
                    return Err(bad("income bundle exceeds finite event bound"));
                }
                events.push(event);
            }
            let Some(next) = next else { break };
            if examined >= MAX_PROVENANCE_ROWS {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "income provenance scan budget exhausted"));
            }
            after = Some(next);
        }
        events.sort_by_key(|event| event.claim);
        proven = Some((state.state_root(), payout.amount, events));
        Ok(())
    })?;
    let Some((allocation_root, amount, events)) = proven else { return Ok(None) };
    if events.is_empty() || events.iter().try_fold(0u64, |sum, event| sum.checked_add(event.sompi)) != Some(amount) {
        return Ok(None);
    }
    let body = native.get_block(payment).map_err(io::Error::other)?;
    if body.hash() != payment {
        return Err(bad("income payment body differs from its selected header"));
    }
    let coinbase = body.transactions.first().ok_or_else(|| bad("income payment has no coinbase"))?;
    if coinbase.subnetwork_id != crate::subnets::SUBNETWORK_ID_COINBASE || !coinbase.inputs.is_empty() {
        return Err(bad("service payout is not a native coinbase output"));
    }
    let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&recipient.as_bytes());
    let mut outputs =
        coinbase.outputs.iter().enumerate().filter(|(_, output)| output.value == amount && output.script_public_key == script);
    let Some((index, _)) = outputs.next() else { return Ok(None) };
    if outputs.next().is_some() {
        return Ok(None);
    } // Reject ambiguous matching miner/other output.
    let outpoint = TransactionOutpoint::new(coinbase.id(), u32::try_from(index).map_err(|_| bad("income output index overflow"))?);
    let utxo_daa = body.header.daa_score;
    if require_unspent {
        let Some(entry) = native.get_virtual_utxo_entry(outpoint) else { return Ok(None) };
        if !entry.is_coinbase
            || entry.amount != amount
            || entry.script_public_key != script
            || entry.block_daa_score != utxo_daa
            || !crate::dns_finality::coinbase_spend_settled(
                entry.block_daa_score,
                native.get_virtual_daa_score(),
                params.coinbase_spend_maturity(),
                None,
            )
            || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&outpoint)
        {
            return Ok(None);
        }
    }
    if stable(native, tip)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let proof = NativeServiceIncomeV1 {
        genesis: params.genesis.hash,
        recipient,
        allocation_block: allocation,
        allocation_root,
        payment_block: payment,
        outpoint,
        sompi: amount,
        utxo_daa,
        events,
    };
    proof.check_bundle()?;
    Ok(Some(proof))
}
