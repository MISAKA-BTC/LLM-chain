//! The action, original packet and payment must survive a selected-prefix
//! change. Confirmation height belongs to the checked view of an ordinary
//! non-coinbase input, not to its transaction or its signed spending terms.
use super::super::{action_id, action_journal, check_role_source, handover_votes};
use super::{PacketCost, Policy, SourceClass, digest, reservation};
use crate::palw_tb1_holder::successor_exchange::fast_cycle::Pending;
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::Config,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair;
use std::{io, path::Path};

pub(super) fn legacy_binding(
    config: &Config,
    worker: Hash64,
    packet: &Pending,
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    cap: u64,
    unsigned: &Transaction,
) -> io::Result<Vec<u8>> {
    borsh::to_vec(&(
        b"MISAKA/resident-funded-packet/v1".as_slice(),
        config.params.genesis.hash,
        config.params.consensus_params_id(),
        config.params.consensus_schedule_id(),
        worker,
        packet.action,
        packet,
        point,
        entry,
        cap,
        unsigned,
    ))
}

impl Policy {
    pub(super) fn cycle_binding(
        &self,
        action: Hash64,
        config: &Config,
        worker: Hash64,
        packet: &Pending,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        class: SourceClass,
        cap: u64,
        unsigned: &Transaction,
    ) -> io::Result<Vec<u8>> {
        let prior = self.reservations.get(&action);
        let height_bound = entry.is_coinbase || class != SourceClass::SpendableNative;
        if height_bound || prior.is_some() {
            let legacy = legacy_binding(config, worker, packet, point, entry, cap, unsigned)?;
            if height_bound || prior.is_some_and(|r| r.binding == digest(&legacy)) {
                return Ok(legacy);
            }
        }
        // Local journal preimage only. reserve() still requires an exact digest
        // match on retry. A V1 reservation is never silently upgraded to V2.
        borsh::to_vec(&(
            b"MISAKA/resident-funded-packet/v2".as_slice(),
            config.params.genesis.hash,
            config.params.consensus_params_id(),
            config.params.consensus_schedule_id(),
            worker,
            packet.action,
            packet,
            point,
            entry.amount,
            &entry.script_public_key,
            entry.is_coinbase,
            cap,
            unsigned,
        ))
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn fund_cycle_packet(
        &mut self,
        root: &Path,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        epoch: u64,
        worker: Hash64,
        packet: &Pending,
        payer: &MLDSA87KeyPair,
        cap: u64,
        spent: &impl Fn(TransactionOutpoint) -> bool,
        check_packet: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Option<Transaction>> {
        let action = action_id(config.params.genesis.hash, worker, &format!("resident-{}", packet.action))?;
        let Some((point, entry, class)) =
            self.select_ordinary(root, native, config, tip, epoch, action, PacketCost::single(&packet.payload, cap), spent)?
        else {
            return Ok(None);
        };
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            config,
            &payer.verification_key,
            point,
            &entry,
            packet.payload.clone(),
            cap,
        )
        .map_err(io::Error::other)?;
        let binding =
            self.cycle_binding(action, config, worker, packet, point, &entry, class, cap, prepared.unsigned_transaction())?;
        let daa = native.get_virtual_daa_score();
        let record = reservation(action, &binding, &[(point, entry.clone())], class, &prepared, tip, epoch, daa)?;
        handover_votes::current(native, tip, epoch)?;
        if daa < self.terms.not_before_daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.reserve(root, config, record)?;
        let tx = action_journal::sign_reserved(
            root,
            action,
            &binding,
            &format!("resident-funded-{action}.borsh"),
            &prepared,
            payer,
            || {
                handover_votes::current(native, tip, epoch)?;
                check_role_source(native, point, &entry, spent)?;
                check_packet()?;
                handover_votes::current(native, tip, epoch)
            },
        )?;
        handover_votes::current(native, tip, epoch)?;
        self.note_signed_change(root, action, &tx)?;
        Ok(Some(tx))
    }
}
