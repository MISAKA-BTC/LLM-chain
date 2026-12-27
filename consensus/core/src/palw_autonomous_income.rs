//! Read-only proof of realized native service income. An award, POSITION,
//! retained custody, a pending queue entry and a wallet's own change are not
//! spendable income. The native reader checks the full path into one UTXO.
pub mod credit;
pub use drain::ServiceDrainProgressV1;
mod drain;
#[cfg(test)]
mod tests;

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
        Ok(Hash64::from_bytes(Sha3_512::new()
            .chain_update(b"MISAKA/autonomous/native-service-income/v1")
            .chain_update(borsh::to_vec(self)?).finalize().into()))
    }

    pub fn check_bundle(&self) -> io::Result<()> {
        let first = self.events.first().ok_or_else(|| bad("empty native service income bundle"))?;
        // The award ledger reserves one Work and one issued outpoint per Claim.
        // Multiple service legs for the same Claim/payee are already combined.
        let mut works = std::collections::BTreeSet::new();
        let mut funding = std::collections::BTreeSet::new();
        if self.events.len() > MAX_BUNDLE_EVENTS || self.sompi == 0
            || self.payment_block == self.allocation_block || self.utxo_daa < first.allocated_daa
            || self.events.windows(2).any(|pair| pair[0].claim >= pair[1].claim)
            || self.events.iter().any(|event| event.allocated_at != self.allocation_block
                || event.protocol_profile != first.protocol_profile || event.allocated_daa != first.allocated_daa
                || event.recipient != self.recipient || event.sompi == 0 || !works.insert(event.work)
                || !funding.insert((event.original_funding.transaction_id, event.original_funding.index)))
            || self.events.iter().try_fold(0u64, |sum, event| sum.checked_add(event.sompi)) != Some(self.sompi) {
            return Err(bad("service income events do not exactly partition their one native output"));
        }
        Ok(())
    }
}

fn bad(why: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, why) }

#[derive(Clone, Copy, PartialEq, Eq)]
struct Publication {
    epoch: u64,
    generation: u64,
}

fn stable(native: &(impl ConsensusApi + ?Sized), tip: Hash64) -> io::Result<Publication> {
    let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let (status, good) = native.pruning_import_status().map_err(io::Error::other)?;
    if native.get_checked_sink_v1().map_err(history_read)? != tip || native.is_consensus_in_transitional_ibd_state()
        || !good || status.active.is_some() || status.utxos_started || status.utxos_imported {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if native.palw_producer_read_generation_v1() != Some(generation) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Publication { epoch: status.epoch, generation })
}

// A failed join of two selected-history records is no more conclusive
// than a successful one when the publication changed between the reads.
fn in_publication<T>(
    native: &(impl ConsensusApi + ?Sized), tip: Hash64, read: impl FnOnce(Publication) -> io::Result<T>,
) -> io::Result<T> {
    let snapshot = stable(native, tip)?;
    let result = read(snapshot);
    if stable(native, tip)? != snapshot { return Err(io::ErrorKind::WouldBlock.into()); }
    result
}

/// Bounded native discovery by existing custody key. A page cursor is only a
/// scheduling hint: every chosen output is authenticated afresh by read().
pub fn allocation_page(
    native: &(impl ConsensusApi + ?Sized), tip: Hash64, recipient: Hash64, after: Option<Hash64>,
) -> io::Result<(Vec<Hash64>, Option<Hash64>)> {
    in_publication(native, tip, |_| {
        let mut result = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if result.is_some() { return Err(bad("income discovery repeated its selected snapshot")); }
            if state.last_point().is_none_or(|point| point.block != tip) {
                return Err(bad("income discovery snapshot differs from selected tip"));
            }
            let (events, next) = state.moe3_service_income_page(recipient, after, PAGE_ROWS)?;
            let allocations = events.into_iter().map(|event| event.allocated_at)
                .collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            result = Some((allocations, next));
            Ok(())
        })?;
        result.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    })
}

/// Accept a selected queue backlog only while the complete original credit
/// remains unchanged. A pooled output with any other allocation is unavailable.
pub fn read(
    native: &(impl ConsensusApi + ?Sized), params: &Params, tip: Hash64, allocation: Hash64, recipient: Hash64,
) -> io::Result<Option<NativeServiceIncomeV1>> {
    read_origin(native, params, tip, allocation, recipient, true)
}

/// Reauthenticate an origin after its output was consumed. This grants no
/// spending authority; the caller separately proves the exact next spend.
pub fn recheck_spent_origin(
    native: &(impl ConsensusApi + ?Sized), params: &Params, tip: Hash64, expected: &NativeServiceIncomeV1,
) -> io::Result<bool> {
    expected.check_bundle()?;
    Ok(read_origin(native, params, tip, expected.allocation_block, expected.recipient, false)?.as_ref() == Some(expected))
}

/// Single-event historical evidence for a later Job's consumed input.
/// This function cannot grant a spend or stand in for the live UTXO reader.
pub fn historical_service_payment(
    native: &(impl ConsensusApi + ?Sized), params: &Params, tip: Hash64, event: &ServiceIncomeEventV1,
) -> io::Result<Option<NativeServiceIncomeV1>> {
    Ok(historical_service_bundle(native, params, tip, event)?
        .filter(|proof| proof.events.as_slice() == std::slice::from_ref(event)))
}

/// The entire spent outpoint, not one independently spendable coin per
/// contributor. The consumer must still identify the accepting transaction.
pub fn historical_service_bundle(
    native: &(impl ConsensusApi + ?Sized), params: &Params, tip: Hash64, event: &ServiceIncomeEventV1,
) -> io::Result<Option<NativeServiceIncomeV1>> {
    Ok(read_origin(native, params, tip, event.allocated_at, event.recipient, false)?
        .filter(|proof| proof.events.contains(event)))
}

fn read_origin(
    native: &(impl ConsensusApi + ?Sized), params: &Params, tip: Hash64, allocation: Hash64,
    recipient: Hash64, require_unspent: bool,
) -> io::Result<Option<NativeServiceIncomeV1>> {
    in_publication(native, tip, |snapshot| {
        read_in_publication(native, params, tip, allocation, recipient, require_unspent, snapshot)
    })
}

fn spent_in_both_views(native: &(impl ConsensusApi + ?Sized), outpoint: TransactionOutpoint) -> io::Result<bool> {
    let selected = native.get_checked_selected_utxo_entry_v1(outpoint)?;
    let virtual_entry = native.get_checked_virtual_utxo_entry_v1(outpoint)?;
    Ok(selected.is_none() && virtual_entry.is_none())
}

fn history_read(error: crate::errors::consensus::ConsensusError) -> io::Error {
    use crate::errors::consensus::ConsensusError::{BlockNotFound, HeaderNotFound, MissingData};
    match error {
        BlockNotFound(_) | HeaderNotFound(_) | MissingData(_) => io::Error::new(io::ErrorKind::WouldBlock, error),
        _ => error.into_history_io_v1(),
    }
}

/// Authenticate the full retained payment or direct Job body before reading
/// its outputs or signed payload. The caller separately checks selection and
/// the exact accepting child in the same publication.
pub fn checked_income_block(native: &(impl ConsensusApi + ?Sized), block: Hash64) -> io::Result<crate::block::Block> {
    let body = native.get_block(block).map_err(history_read)?;
    check_income_body(&body, block)?;
    Ok(body)
}

fn check_income_body(body: &crate::block::Block, block: Hash64) -> io::Result<()> {
    use crate::palw_native_resource_v1::NativeDecodeErrorV1::{Decode, Resource};
    crate::palw_tb1::verify_accepted_body(body, block).map_err(|err| match err {
        Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
        Decode(_) => bad("income body differs from its selected commitment"),
    })?;
    let coinbase = body.transactions.first().ok_or_else(|| bad("income body has no coinbase"))?;
    if !coinbase.is_coinbase() || !coinbase.inputs.is_empty() || !coinbase.id_is_current()
        || body.transactions.iter().skip(1).any(|tx| tx.is_coinbase()) {
        return Err(bad("income body lacks a unique native coinbase"));
    }
    Ok(())
}

fn read_in_publication(
    native: &(impl ConsensusApi + ?Sized), params: &Params, tip: Hash64, allocation: Hash64,
    recipient: Hash64, require_unspent: bool, epoch: Publication,
) -> io::Result<Option<NativeServiceIncomeV1>> {
    if allocation == Hash64::default() || recipient == Hash64::default()
        || !native.palw_gc2_checked_ancestor_v1(allocation, tip)? { return Ok(None); }
    let mut called = false;
    let mut proven = None;
    native.palw_tb1_read_schedule_state(tip, allocation, &mut |state| {
        if called { return Err(bad("income proof repeated its selected source")); }
        called = true;
        let point = state.last_point().ok_or_else(|| bad("missing income allocation point"))?;
        if point.block != allocation { return Err(bad("income allocation state differs from selected source")); }
        let Some(queue) = drain::Queue::read(state, recipient)? else { return Ok(()) };
        let profile = params.isolated_gc2_profile_at(point.daa_score)
            .ok_or_else(|| bad("service income lacks its adopted GC2 source profile"))?;
        let (root, events) = state.moe3_service_allocation_events(native, recipient, profile.id())?;
        proven = Some((root, queue, profile, events));
        Ok(())
    })?;
    if !called { return Err(io::ErrorKind::WouldBlock.into()); }
    let Some((allocation_root, queue, profile, events)) = proven else { return Ok(None) };
    let amount = queue.row.amount;
    if events.is_empty() || events.iter().try_fold(0u64, |sum, event| sum.checked_add(event.sompi)) != Some(amount) {
        return Ok(None);
    }
    let Some((payment, drain)) = drain::locate(native, params, tip, epoch, allocation, queue, profile)? else {
        return Ok(None);
    };
    let body = checked_income_block(native, payment)?;
    let coinbase = body.transactions.first().ok_or_else(|| bad("income payment has no coinbase"))?;
    if body.header.daa_score < events[0].allocated_daa
        || params.isolated_gc2_profile_at(body.header.daa_score).is_none_or(|p| p.id() != profile.id()) {
        return Err(bad("income payment precedes allocation or differs from its source profile"));
    }
    let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&recipient.as_bytes());
    let Some(index) = drain.output_index(&coinbase.outputs) else { return Ok(None) };
    let outpoint = TransactionOutpoint::new(coinbase.id(), u32::try_from(index).map_err(|_| bad("income output index overflow"))?);
    let Some(accepted) = credit::payment_acceptance(native, tip, payment, coinbase.id(), profile.manifest().history)? else {
        return Ok(None);
    };
    let utxo_daa = accepted.utxo_daa;
    if accepted.block == allocation || utxo_daa < body.header.daa_score {
        return Err(bad("income coinbase acceptance precedes its payment"));
    }
    if require_unspent {
        let Some(entry) = native.get_checked_virtual_utxo_entry_v1(outpoint)? else { return Ok(None) };
        if native.get_checked_selected_utxo_entry_v1(outpoint)?.as_ref() != Some(&entry)
            || !entry.is_coinbase || entry.amount != amount || entry.script_public_key != script || entry.block_daa_score != utxo_daa
            || !crate::dns_finality::coinbase_spend_settled(entry.block_daa_score, native.get_virtual_daa_score(),
                params.coinbase_spend_maturity(), None)
            || native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&outpoint) { return Ok(None); }
    } else if !spent_in_both_views(native, outpoint)? {
        return Ok(None);
    }
    let proof = NativeServiceIncomeV1 { genesis: params.genesis.hash, recipient, allocation_block: allocation,
        allocation_root, payment_block: payment, outpoint, sompi: amount, utxo_daa, events };
    proof.check_bundle()?;
    Ok(Some(proof))
}

#[cfg(test)]
mod publication_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Reader(AtomicU64);
    impl ConsensusApi for Reader {
        fn get_sink(&self) -> Hash64 { Hash64::from_u64_word(88) }
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.0.fetch_add(1, Ordering::SeqCst))
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
        fn pruning_import_status(&self) -> Result<(crate::pruning::PruningImportSessionStateV1, bool), crate::errors::pruning::PruningImportError> {
            Ok((Default::default(), true))
        }
        fn get_virtual_utxo_entry(&self, _: TransactionOutpoint) -> Option<crate::tx::UtxoEntry> {
            panic!("checked lookup must not use the legacy lossy interface")
        }
    }

    #[test]
    fn same_tip_generation_change_and_unchecked_stores_never_prove_absence() {
        let reader = Reader(AtomicU64::new(7));
        assert_eq!(stable(&reader, reader.get_sink()).err().unwrap().kind(), io::ErrorKind::WouldBlock);
        let outpoint = TransactionOutpoint::new(reader.get_sink(), 1);
        assert_eq!(reader.get_checked_virtual_utxo_entry_v1(outpoint).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }
}
