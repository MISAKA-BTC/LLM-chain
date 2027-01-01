//! The Full acceptance page includes every transaction of this accepting
//! block. Inspect it before dropping the rows other than the requested
//! payment. An equal DAA alone does not identify an intra-block output.
pub(super) mod sources;
use super::*;
use kaspa_consensus_core::{palw_funded_escrow_v1::palw_wrapped_tfo1_provisional_lock_v1, palw_mode_v2::PalwConsensusMode};
use kaspa_consensus_core::{palw_minimal_review_v1::fees::MinimalReviewFeeInstructionV1, palw_state_v2::PalwChainStateV2};
use kaspa_rpc_core::{RpcOptionalTransaction as Row, RpcOptionalTransactionInput};

#[derive(Debug, Default)]
pub(super) struct Created {
    pub(super) points: Vec<TransactionOutpoint>,
    pub(super) origins: Vec<sources::Origin>,
    // Only receipts whose change is actually nominated for a fee.
    reviews: Vec<(MinimalReviewFeeInstructionV1, TransactionOutpoint, Hash64)>,
}

impl Created {
    pub(super) fn check_service_changes(&self, state: &PalwChainStateV2, slot: &Position) -> io::Result<()> {
        let point = state.last_point().ok_or_else(missing_history)?;
        if point.block != slot.accepting_block || point.daa_score != slot.accepted_daa || point.blue_score != slot.accepted_blue_score
        {
            return Err(held());
        }
        // A paid GC2 stage returns every output to its original
        // sponsor. A paid review protects only the payer's change.
        for p in &self.points {
            if state
                .gc2_dealer_stage_payment(p.transaction_id)
                .map_err(|_| missing_history())?
                .is_some_and(|payment| payment.accepted_at().block == point.block)
            {
                return Err(held());
            }
        }
        for (instruction, p, signed) in &self.reviews {
            if state.minimal_review_fee_change_v1(instruction, p.transaction_id, *signed).map_err(|_| missing_history())? == Some(*p) {
                return Err(held());
            }
        }
        Ok(())
    }
}

fn point(input: &RpcOptionalTransactionInput) -> io::Result<TransactionOutpoint> {
    input.previous_outpoint.ok_or_else(missing_history)?.try_into().map_err(|_| missing_history())
}

// merge_fee_scope::scan uses this height-independent extractor before
// applying the mergeset. The declaration binds only its carrier's own
// output, and still reserves it if no Bond row survives the fold.
fn declared_bond(source: &Transaction) -> Option<TransactionOutpoint> {
    use kaspa_consensus_core::{
        palw_lifecycle_objects_v2::palw_lifecycle_objects_from_accepted_txs_v2, palw_state_v2::PalwConsensusObjectV2,
    };
    if source.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    let result = palw_lifecycle_objects_from_accepted_txs_v2(std::slice::from_ref(source));
    result.objects.into_iter().find_map(|carried| match carried.object {
        PalwConsensusObjectV2::BondRegistered { bond, .. } => Some(bond.0),
        _ => None,
    })
}

// An older coin can be declared again in the raw body, even when the
// duplicate transaction is omitted from Full. The queried points
// are indexed once across all sources of the acceptance.
fn check_declarations(points: &[TransactionOutpoint], body: &[Transaction]) -> io::Result<()> {
    for source in body {
        if source.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || points.binary_search_by_key(&source.id(), |p| p.transaction_id).is_err()
        {
            continue;
        }
        if declared_bond(source).is_some_and(|bond| {
            points.binary_search_by_key(&(bond.transaction_id, bond.index), |p| (p.transaction_id, p.index)).is_ok()
        }) {
            return Err(held());
        }
    }
    Ok(())
}

fn provisional(params: &Params, daa: u64, source: &Transaction) -> Option<TransactionOutpoint> {
    // Declared bonds and wrapped escrow carriers use distinct
    // subnetworks. Only the latter is subject to the TIR fence.
    if source.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
        return declared_bond(source);
    }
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
pub(super) fn payment(params: &Params, slot: &Position, mut rows: Vec<Row>) -> io::Result<(Row, Created)> {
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
    let mut created = Created::default();
    for (i, other) in rows.into_iter().enumerate() {
        let info = other.verbose_data.as_ref().ok_or_else(missing_history)?;
        let id = info.transaction_id.ok_or_else(missing_history)?;
        if other.inputs.len() > params.max_tx_inputs || other.outputs.len() > params.max_tx_outputs {
            return Err(held());
        }
        // Membership commits the ID, not the verbose input hints. Move
        // one row at a time and recompute its covered outpoints even
        // when the peer claims there is no overlap.
        let carrier = info.block_hash;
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
        let signed = signed.ok_or_else(missing_history)?;
        if i >= ordinal || hash(&source) != signed {
            return Err(held());
        }
        created.origins.try_reserve(1).map_err(|_| held())?;
        created.origins.push(sources::Origin {
            source: carrier.ok_or_else(missing_history)?,
            tx: id,
            signed,
            index: None,
            seen: false,
        });
        let locked = provisional(params, slot.accepted_daa, &source);
        for (p, input) in &inputs[start..] {
            if p.transaction_id != id {
                break;
            }
            confirm_coin(input, &source, locked, slot.accepted_daa)?;
            if Some(*p) != debit {
                if created.points.is_empty() {
                    created.points.try_reserve_exact(inputs.len()).map_err(|_| held())?;
                }
                created.points.push(*p);
                if p.index == 1 && source.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE {
                    if let Ok(instruction) = MinimalReviewFeeInstructionV1::decode(&source.payload) {
                        created.reviews.try_reserve(1).map_err(|_| held())?;
                        created.reviews.push((instruction, *p, signed));
                    }
                }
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

    pub(super) fn row(tx: &Transaction) -> Row {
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

    pub(super) fn tx(point: TransactionOutpoint, seed: u8) -> Transaction {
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

    pub(super) fn receipt(source: &Transaction, index: u32) -> (Position, Row) {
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
        let (_, created) = verify(&position, vec![parent.clone(), row(&source), pay.clone(), row(&other)]).unwrap();
        assert_eq!(created.points, [TransactionOutpoint::new(source.id(), 1)]);
        assert!(verify(&position, vec![parent.clone(), row(&source), pay.clone(), row(&duplicate)]).is_err());
        let mut hidden = row(&duplicate);
        hidden.inputs[0].previous_outpoint = Some(TransactionOutpoint::new(source.id(), 0).into());
        assert!(verify(&position, vec![parent.clone(), row(&source), pay.clone(), hidden]).is_err());
        position.tx_ordinal = 1;
        assert!(verify(&position, vec![parent.clone(), pay.clone(), row(&source)]).is_err());
        // The DAA can plateau. The coin may be from an older parent.
        assert!(verify(&position, vec![parent, pay]).unwrap().1.points.is_empty());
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
        assert_eq!(read(12, false).unwrap().1.points, [fee]);
        assert_eq!(read(14, false).unwrap().1.points, [fee, first]);
        assert!(source_history_unavailable(&read(14, true).unwrap_err()));
    }

    #[test]
    fn review_carrier_reopens_only_the_fee_change_and_never_tags_the_payee() {
        use kaspa_consensus_core::palw_minimal_review_v1::ReviewRoleV1;
        let h = Hash64::from_u64_word;
        let mut source = tx(TransactionOutpoint::new(h(32), 1), 6);
        let instruction = MinimalReviewFeeInstructionV1 {
            version: 2,
            offer: h(3),
            claim: h(4),
            allocation: h(5),
            role: ReviewRoleV1::G14,
            position: 0,
            sequence: 1,
        };
        source.payload = instruction.encode().unwrap();
        source.finalize();
        let parent = tx(TransactionOutpoint::new(h(33), 2), 2);
        let check = |index| {
            let (pos, target) = receipt(&source, index);
            payment(&SIMNET_PARAMS, &pos, vec![row(&parent), row(&source), target]).unwrap().1
        };
        assert!(check(0).reviews.is_empty());
        assert_eq!(check(1).reviews, [(instruction, TransactionOutpoint::new(source.id(), 1), hash(&source))]);
    }

    pub(super) fn declaration(collateral: u64, index: u32) -> Transaction {
        use kaspa_consensus_core::{
            palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
            palw_state_v2::{PalwBondKeyV2, PalwConsensusObjectV2},
        };
        let mut source = tx(TransactionOutpoint::new(Hash64::from_u64_word(2), 1), 6);
        let object = PalwConsensusObjectV2::BondRegistered {
            bond: PalwBondKeyV2(TransactionOutpoint::new(Hash64::default(), index)),
            pubkey: vec![7; 4],
            operator_pubkey: vec![21; 8],
            collateral,
            payout_payload: Hash64::from_bytes([6; 64]),
            capable_classes: Default::default(),
            signature: vec![1; 8],
        };
        source.payload = borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap();
        source.finalize();
        source
    }

    #[test]
    fn full_registration_reserves_the_declared_index_even_without_a_committed_bond() {
        let parent = tx(TransactionOutpoint::new(Hash64::from_u64_word(3), 2), 2);
        let check = |source: &Transaction, index| {
            let (pos, target) = receipt(source, index);
            payment(&SIMNET_PARAMS, &pos, vec![row(&parent), row(source), target])
        };
        let valid = declaration(3, 1);
        assert!(check(&valid, 1).is_err());
        assert_eq!(check(&valid, 0).unwrap().1.points, [TransactionOutpoint::new(valid.id(), 0)]);
        // A declaration above the output's actual value does not bind.
        check(&declaration(4, 1), 1).unwrap();
        check(&declaration(3, 2), 1).unwrap();
    }

    #[test]
    fn raw_repeated_bond_locks_the_fee_even_if_absent_from_full() {
        let repeated = declaration(7, 0);
        let paid = tx(TransactionOutpoint::new(repeated.id(), 0), 8);
        let change = tx(TransactionOutpoint::new(repeated.id(), 1), 8);
        let peer = declaration(6, 0);
        check_declarations(&[paid.inputs[0].previous_outpoint], std::slice::from_ref(&peer)).unwrap();
        check_declarations(&[change.inputs[0].previous_outpoint], std::slice::from_ref(&repeated)).unwrap();
        assert!(check_declarations(&[paid.inputs[0].previous_outpoint], &[paid, repeated]).is_err());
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
