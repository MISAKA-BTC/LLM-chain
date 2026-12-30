//! The Full acceptance page includes every transaction of this accepting
//! block. Inspect it before dropping the rows other than the requested
//! payment. An equal DAA alone does not identify an intra-block output.
use super::*;
use kaspa_consensus_core::{palw_funded_escrow_v1::palw_wrapped_tfo1_provisional_lock_v1, palw_mode_v2::PalwConsensusMode};
use kaspa_rpc_core::{RpcOptionalTransaction as Row, RpcOptionalTransactionInput};

fn point(input: &RpcOptionalTransactionInput) -> io::Result<TransactionOutpoint> {
    input.previous_outpoint.ok_or_else(missing_history)?.try_into().map_err(|_| missing_history())
}

fn provisional(params: &Params, daa: u64, source: &Transaction) -> Option<TransactionOutpoint> {
    if !params.palw_tir_public_conviction_v1_fence().is_some_and(|f| f.is_active(daa)) {
        return None;
    }
    let prefix =
        matches!(&params.palw_consensus_mode, PalwConsensusMode::ConsensusV2(b) if b.state.claim_local_settlement_active_at(daa));
    let answers = params.palw_fp_answer_accounting_v1_fence().is_some_and(|f| f.is_active(daa));
    palw_wrapped_tfo1_provisional_lock_v1(source, prefix, answers)
}

// An earlier native funding carrier may retain just one of its outputs
// for the whole mergeset. Ordinary change of that carrier stays distinct.
fn confirm_coin(
    input: &RpcOptionalTransactionInput,
    source: &Transaction,
    reserved: Option<TransactionOutpoint>,
    daa: u64,
) -> io::Result<()> {
    let p = point(input)?;
    let output = source.outputs.get(p.index as usize).ok_or_else(held)?;
    let entry = input.verbose_data.as_ref().and_then(|data| data.utxo_entry.as_ref()).ok_or_else(missing_history)?;
    if p.transaction_id != source.id()
        || reserved == Some(p)
        || entry.is_coinbase != Some(source.is_coinbase())
        || entry.block_daa_score != Some(daa)
        || entry.amount != Some(output.value)
        || entry.script_public_key.as_ref() != Some(&output.script_public_key)
    {
        return Err(held());
    }
    Ok(())
}

// The caller checked the accepted ID set, transaction ordinal and GC2
// order where applicable. On older profiles this remains an own-node
// observation. No second block page or all-transactions index is built.
pub(super) fn payment(params: &Params, slot: &Position, mut rows: Vec<Row>) -> io::Result<(Row, Vec<TransactionOutpoint>)> {
    let ordinal = slot.tx_ordinal as usize;
    if ordinal == 0 || ordinal >= rows.len() {
        return Err(held());
    }
    let payment = rows.remove(ordinal);
    if payment.inputs.is_empty() || payment.inputs.len() > params.max_tx_inputs {
        return Err(held());
    }
    let mut inputs = Vec::new();
    inputs.try_reserve_exact(payment.inputs.len()).map_err(|_| held())?;
    for input in &payment.inputs {
        inputs.push((point(input)?, input));
    }
    let key = |p: TransactionOutpoint| (p.transaction_id.as_bytes(), p.index);
    inputs.sort_unstable_by_key(|(p, _)| key(*p));
    if inputs.windows(2).any(|pair| pair[0].0 == pair[1].0) || inputs.iter().any(|(p, _)| p.transaction_id == slot.transaction) {
        return Err(held());
    }
    // Only op12 (including Full) consumes a purpose account at input
    // zero. Its cursor is checked separately. In particular, op14 uses
    // ordinary inputs starting at zero. The caller still compares the
    // complete Full transaction to the signed carrier, including payload.
    let payload = payment.payload.as_deref().ok_or_else(missing_history)?;
    let debit = payload.starts_with(&[1, 0, 176, 2, 0, 1, 0, 12]).then(|| point(&payment.inputs[0])).transpose()?;
    let mut created = Vec::new();
    for (i, other) in rows.into_iter().enumerate() {
        let info = other.verbose_data.as_ref().ok_or_else(missing_history)?;
        let id = info.transaction_id.ok_or_else(missing_history)?;
        if other.inputs.len() > params.max_tx_inputs || other.outputs.len() > params.max_tx_outputs {
            return Err(held());
        }
        // Membership commits the ID, not the verbose input hints. Move
        // one row at a time and recompute its covered outpoints even
        // when the peer claims there is no overlap.
        let signed = info.hash;
        let source = Transaction::try_from(other).map_err(|_| missing_history())?;
        if source.id() != id {
            return Err(held());
        }
        for input in &source.inputs {
            if inputs.binary_search_by_key(&key(input.previous_outpoint), |(spent, _)| key(*spent)).is_ok() {
                return Err(held());
            }
        }
        let start = inputs.partition_point(|(p, _)| p.transaction_id.as_bytes() < id.as_bytes());
        if inputs.get(start).is_none_or(|(p, _)| p.transaction_id != id) {
            continue;
        }
        // Removing the target leaves all preceding indices unchanged.
        if i >= ordinal || hash(&source) != signed.ok_or_else(missing_history)? {
            return Err(held());
        }
        let locked = provisional(params, slot.accepted_daa, &source);
        for (p, input) in &inputs[start..] {
            if p.transaction_id != id {
                break;
            }
            confirm_coin(input, &source, locked, slot.accepted_daa)?;
            if Some(*p) != debit {
                if created.is_empty() {
                    created.try_reserve_exact(inputs.len()).map_err(|_| held())?;
                }
                created.push(*p);
            }
        }
    }
    drop(inputs);
    Ok((payment, created))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::params::SIMNET_PARAMS;
    use kaspa_rpc_core::{RpcOptionalTransactionInputVerboseData, RpcOptionalTransactionVerboseData};

    fn row(tx: &Transaction) -> Row {
        let mut r = Row::from(tx);
        r.verbose_data = Some(RpcOptionalTransactionVerboseData {
            transaction_id: Some(tx.id()),
            hash: Some(hash(tx)),
            compute_mass: None,
            block_hash: Some(Hash64::from_u64_word(16)),
            block_time: None,
        });
        r
    }

    fn tx(point: TransactionOutpoint, seed: u8) -> Transaction {
        let script = p2pkh_mldsa87_spk(&[seed; 64]);
        Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(point, vec![], 0, 1)],
            vec![TransactionOutput::new(7, script.clone()), TransactionOutput::new(3, script)],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![seed],
        )
    }

    fn receipt(source: &Transaction, index: u32) -> (Position, Row) {
        let tx = tx(TransactionOutpoint::new(source.id(), index), 3);
        let mut r = row(&tx);
        let output = &source.outputs[index as usize];
        let coin = UtxoEntry::new(output.value, output.script_public_key.clone(), 8, false);
        r.inputs[0].verbose_data = Some(RpcOptionalTransactionInputVerboseData { utxo_entry: Some(coin.into()) });
        (
            Position {
                accepting_block: Hash64::from_u64_word(5),
                transaction: tx.id(),
                accepted_daa: 8,
                accepted_blue_score: 11,
                tx_ordinal: 2,
            },
            r,
        )
    }

    #[test]
    fn sponsor_overlap_distinguishes_other_outputs_and_same_daa_from_same_block() {
        let source = tx(TransactionOutpoint::new(Hash64::from_u64_word(7), 0), 1);
        let (mut position, pay) = receipt(&source, 1);
        let other = tx(TransactionOutpoint::new(source.id(), 0), 4);
        let duplicate = tx(TransactionOutpoint::new(source.id(), 1), 5);
        let parent =
            row(&Transaction::new(TX_VERSION, vec![], vec![], 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_COINBASE, 0, vec![]));
        let verify = |pos: &Position, rows| payment(&SIMNET_PARAMS, pos, rows);
        let (_, points) = verify(&position, vec![parent.clone(), row(&source), pay.clone(), row(&other)]).unwrap();
        assert_eq!(points, [TransactionOutpoint::new(source.id(), 1)]);
        assert!(verify(&position, vec![parent.clone(), row(&source), pay.clone(), row(&duplicate)]).is_err());
        let mut hidden = row(&duplicate);
        hidden.inputs[0].previous_outpoint = Some(TransactionOutpoint::new(source.id(), 0).into());
        assert!(verify(&position, vec![parent.clone(), row(&source), pay.clone(), hidden]).is_err());
        position.tx_ordinal = 1;
        assert!(verify(&position, vec![parent.clone(), pay.clone(), row(&source)]).is_err());
        // The DAA can plateau. The coin may be from an older parent.
        assert!(verify(&position, vec![parent, pay]).unwrap().1.is_empty());
    }

    #[test]
    fn same_block_lock_check_skips_only_the_op12_debit_and_keeps_registration_input_zero() {
        let source = tx(TransactionOutpoint::new(Hash64::from_u64_word(7), 0), 1);
        let first = TransactionOutpoint::new(source.id(), 1);
        let fee = TransactionOutpoint::new(source.id(), 0);
        let parent = tx(TransactionOutpoint::new(Hash64::from_u64_word(8), 0), 2);
        let read = |op, missing| {
            let (mut pos, mut original) = receipt(&source, 1);
            let (_, second) = receipt(&source, 0);
            let mut charge = tx(first, 3);
            charge.inputs.push(TransactionInput::new(fee, vec![], 0, 1));
            charge.payload = vec![1, 0, 176, 2, 0, 1, 0, op];
            charge.finalize();
            pos.transaction = charge.id();
            let mut target = row(&charge);
            original.inputs.extend(second.inputs);
            target.inputs = original.inputs;
            if missing {
                target.payload = None;
            }
            payment(&SIMNET_PARAMS, &pos, vec![row(&parent), row(&source), target])
        };
        assert_eq!(read(12, false).unwrap().1, [fee]);
        assert_eq!(read(14, false).unwrap().1, [fee, first]);
        assert!(source_history_unavailable(&read(14, true).unwrap_err()));
    }

    #[test]
    fn earlier_funding_output_never_finances_fees_but_its_change_can() {
        let source = tx(TransactionOutpoint::new(Hash64::from_u64_word(7), 0), 1);
        let (_, funded) = receipt(&source, 0);
        let (_, mut change) = receipt(&source, 1);
        let reserved = Some(TransactionOutpoint::new(source.id(), 0));
        assert!(confirm_coin(&funded.inputs[0], &source, reserved, 8).is_err());
        confirm_coin(&change.inputs[0], &source, reserved, 8).unwrap();
        assert!(confirm_coin(&change.inputs[0], &source, reserved, 9).is_err());
        change.inputs[0].verbose_data.as_mut().unwrap().utxo_entry.as_mut().unwrap().amount = Some(7);
        assert!(confirm_coin(&change.inputs[0], &source, reserved, 8).is_err());
    }
}
