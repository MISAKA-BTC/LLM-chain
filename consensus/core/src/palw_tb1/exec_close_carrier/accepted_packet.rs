//! Recover the native fee transactions of a shared paid close from a selected
//! receipt. This is a read path, not an alternate admission or UTXO verifier.
use super::{
    ExecCloseCarrier, Moe2ExecSlot, input_set_root,
    template_packet::{ExecTemplateRole, distinct_paid_inputs, exec_template_role},
};
use crate::{
    Hash64,
    block::Block,
    config::params::Params,
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_registration::ExecRegistrationProfile,
        moe2_exec_close::{BALLOT_PROGRAM_TAG, Moe2ExecCloseReceipt, Moe2ExecCloseRules},
        panel_payee, panel_policy, verify_accepted_body,
    },
    tx::{Transaction, TransactionOutpoint},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io,
};

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn check_selected_body(block: &Block, receipt: &Moe2ExecCloseReceipt, selected: &Moe2ExecCloseReceipt) -> io::Result<()> {
    if selected.block != block.hash()
        || selected.block != receipt.block
        || selected.selected_parent != receipt.selected_parent
        || selected.preparation != receipt.preparation
        || selected.freeze_id != receipt.freeze_id
    {
        return Err(invalid("EXEC receipt differs from selected state"));
    }
    verify_accepted_body(block, selected.block).map_err(|err| match err {
        NativeDecodeErrorV1::Decode(()) => invalid("EXEC body differs from its selected header"),
        NativeDecodeErrorV1::Resource(why) => io::Error::other(why),
    })
}

impl<'a> ExecCloseCarrier<'a> {
    /// Return the original close, one opening per distinct signed descriptor
    /// and the complete set of PANEL payment directions in native body order.
    /// Only for the common paid EXEC path. The caller must still match every
    /// returned transaction (including its witness) against the selected
    /// accepting child's UTXO acceptance data before starting inference.
    pub fn accepted_paid_transactions_v1(
        block: &'a Block,
        receipt: &Moe2ExecCloseReceipt,
        state: &PalwChainStateV2,
        params: &Params,
    ) -> io::Result<Vec<&'a Transaction>> {
        let selected = state
            .tb1_exec_close_receipt(block.hash())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing selected EXEC receipt"))?;
        check_selected_body(block, receipt, &selected)?;
        let daa = block.header.daa_score;
        let rules = Moe2ExecCloseRules::from_params(params).ok_or_else(|| invalid("missing paid EXEC profile"))?;
        let policy = panel_policy::public_panel_policy(params, daa)?;
        let max_bytes = usize::try_from(rules.max_block_mass).map_err(|_| invalid("EXEC mass bound overflow"))?;
        let carrier = Self::from_block(block, usize::from(policy.max_originals), max_bytes)
            .map_err(|_| invalid("missing or invalid paid EXEC carrier"))?;
        if daa < rules.private_from
            || carrier.closure.round.chain_id != rules.chain
            || carrier.preparation != selected.preparation
            || carrier.closure.commitment(selected.selected_parent) != selected.freeze_id
            || !carrier.supports_contexts_at(params, daa)
        {
            return Err(invalid("paid EXEC differs from its network, preparation or selected freeze"));
        }

        // The accepted body commits to the signatures already checked using
        // preparation-time funder keys. Never substitute a later owner's key.
        let mut descriptors = BTreeSet::new();
        let mut protected = HashSet::new();
        let mut allocations = BTreeMap::new();
        let mut registrations = BTreeSet::new();
        for record in &carrier.records {
            let row = carrier.decode_context(record.context).map_err(|_| invalid("invalid paid EXEC context"))?;
            let descriptor = match row.profile {
                ExecRegistrationProfile::PrivatePaidQf1 { descriptor, .. }
                | ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } => descriptor,
                _ => return Err(invalid("expected a common paid EXEC registration")),
            };
            let quote = row.quote.ok_or_else(|| invalid("missing paid EXEC quote"))?;
            if row.fast_final.is_some()
                || record.quote_consent.is_none()
                || record.funding_ref != Moe2ExecSlot::consent_ref(row.key, record.slot)
                || !registrations.insert(row.key)
            {
                return Err(invalid("missing or repeated paid EXEC registration binding"));
            }
            allocations.insert(record.slot, (row.key, record.funding_ref));
            descriptors.insert(descriptor);
            protected.insert(quote.funding_bond.0);
        }
        let root = input_set_root(carrier.preparation, carrier.qualified_rounds.as_bytes(), &allocations)
            .map_err(|_| invalid("invalid paid EXEC allocation set"))?;
        if descriptors.is_empty() || root != carrier.closure.consumer_set_root {
            return Err(invalid("paid EXEC differs from the complete frozen registration set"));
        }
        let payees = panel_payee::read_close(state, &rules.chain, &selected.freeze_id, daa, &block.transactions).map_err(invalid)?;
        if payees.len() != policy.candidates.len()
            || !policy.candidates.iter().all(|(actor, _)| payees.iter().any(|payee| payee.0 == *actor))
        {
            return Err(invalid("missing signed PANEL payment direction for shared EXEC"));
        }
        protected.extend(payees.iter().map(|(_, bond, _)| bond.0));
        collect_required(&block.transactions, &descriptors, payees.len(), &protected)
    }
}

fn collect_required<'a>(
    txs: &'a [Transaction],
    descriptors: &BTreeSet<Hash64>,
    payees: usize,
    protected: &HashSet<TransactionOutpoint>,
) -> io::Result<Vec<&'a Transaction>> {
    let mut found = BTreeSet::new();
    let mut rows = Vec::new();
    let mut close = false;
    let mut directions = 0;
    for tx in txs {
        match exec_template_role(tx) {
            Some(ExecTemplateRole::Close) if !close => close = true,
            Some(ExecTemplateRole::Close) => return Err(invalid("duplicate EXEC carrier")),
            Some(ExecTemplateRole::Payee) => directions += 1,
            Some(ExecTemplateRole::Program) => {
                let (raw, wire) = tx.payload[BALLOT_PROGRAM_TAG.len()..]
                    .split_first_chunk::<64>()
                    .ok_or_else(|| invalid("short EXEC descriptor"))?;
                let descriptor = Hash64::from_bytes(*raw);
                // A disclosure not named by this frozen set is not a
                // prerequisite for the Job, even if present in the block.
                if !descriptors.contains(&descriptor) {
                    continue;
                }
                if wire.is_empty() || wire.len() > MAX_PROGRAM_DISCLOSURE_BYTES || !found.insert(descriptor) {
                    return Err(invalid("missing or duplicate EXEC disclosure"));
                }
            }
            None => continue,
        }
        rows.push(tx);
    }
    if !close || directions != payees || found.len() != descriptors.len() || !distinct_paid_inputs(&rows, protected) {
        return Err(invalid("incomplete or conflicting paid EXEC transaction group"));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::palw_t12_shipped_params,
        header::Header,
        palw_tb1::exec_close_carrier::EXEC_CLOSE_CARRIER_TAG,
        subnets::{SUBNETWORK_ID_NATIVE, SUBNETWORK_ID_PALW_LIFECYCLE},
        tx::TransactionInput,
    };

    fn tx(tag: &[u8], i: u64) -> Transaction {
        let point = TransactionOutpoint::new(Hash64::from_u64_word(i), 0);
        Transaction::new(
            0,
            vec![TransactionInput::new(point, vec![1], 0, 0)],
            vec![],
            i,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            tag.to_vec(),
        )
    }

    fn disclosure(descriptor: Hash64, i: u64) -> Transaction {
        let payload = [BALLOT_PROGRAM_TAG.as_slice(), descriptor.as_byte_slice(), &[0x77]].concat();
        tx(&payload, i)
    }

    #[test]
    fn shared_exec_recovers_required_transactions_in_body_order_only_once() {
        let a = Hash64::from_u64_word(11);
        let b = Hash64::from_u64_word(12);
        let required = BTreeSet::from([a, a, b]);
        let mut mimic = tx(panel_payee::TAG, 1);
        mimic.subnetwork_id = SUBNETWORK_ID_NATIVE;
        mimic.finalize();
        let rows = vec![
            mimic,
            disclosure(b, 2),
            tx(b"ordinary", 3),
            tx(panel_payee::TAG, 4),
            tx(EXEC_CLOSE_CARRIER_TAG, 5),
            disclosure(Hash64::from_u64_word(13), 6),
            tx(panel_payee::TAG, 7),
            disclosure(a, 8),
            tx(panel_payee::TAG, 9),
        ];
        let protected = HashSet::new();
        let needed = [1usize, 3, 4, 6, 7, 8];
        assert_eq!(collect_required(&rows, &required, 3, &protected).unwrap(), needed.iter().map(|&i| &rows[i]).collect::<Vec<_>>());
        for index in needed {
            let mut missing = rows.clone();
            missing.remove(index);
            assert!(collect_required(&missing, &required, 3, &protected).is_err());
            let mut duplicate = rows.clone();
            let mut alternative = rows[index].clone();
            alternative.inputs[0].signature_script.push(5);
            alternative.finalize();
            assert_eq!(alternative.id(), rows[index].id());
            duplicate.push(alternative);
            assert!(collect_required(&duplicate, &required, 3, &protected).is_err());
            let bond = HashSet::from([rows[index].inputs[0].previous_outpoint]);
            assert!(collect_required(&rows, &required, 3, &bond).is_err());
        }
        let mut competing = rows.clone();
        competing[1].inputs[0].previous_outpoint = rows[3].inputs[0].previous_outpoint;
        competing[1].finalize();
        assert!(collect_required(&competing, &required, 3, &protected).is_err());
    }

    #[test]
    fn shared_exec_rechecks_selected_receipt_and_merkle_even_for_equal_ids() {
        let mut rows = vec![tx(EXEC_CLOSE_CARRIER_TAG, 1), tx(panel_payee::TAG, 2)];
        let mut header = Header::from(&palw_t12_shipped_params().genesis);
        header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(rows.iter());
        header.finalize();
        let block = Block::new(header.clone(), rows.clone());
        let selected = Moe2ExecCloseReceipt {
            block: block.hash(),
            selected_parent: Hash64::from_u64_word(3),
            preparation: Hash64::from_u64_word(4),
            freeze_id: [5; 64],
        };
        check_selected_body(&block, &selected, &selected).unwrap();
        let mut prior = selected.clone();
        prior.selected_parent = Hash64::from_u64_word(6);
        assert!(check_selected_body(&block, &prior, &selected).is_err());
        let mut prior = selected.clone();
        prior.freeze_id[0] ^= 1;
        assert!(check_selected_body(&block, &prior, &selected).is_err());
        rows[1].inputs[0].signature_script.push(9);
        rows[1].finalize();
        assert_eq!(rows[1].id(), block.transactions[1].id());
        assert!(check_selected_body(&Block::new(header, rows), &selected, &selected).is_err());
    }
}
