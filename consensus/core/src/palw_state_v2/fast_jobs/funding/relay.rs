//! Relay policy for one funded W12 Original. The other packet members
//! arrive independently. This reader cannot issue a payment capability.
use super::*;
use crate::{
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, authenticated_first_payer_key},
    palw_state_v2::moe3_award,
    palw_tb1::{direct, qf1_original_carrier},
    tx::PopulatedTransaction,
};

fn live_input(tx: &Transaction, entry: &UtxoEntry, daa: u64, maturity: u64) -> io::Result<TransactionOutpoint> {
    let [input] = tx.inputs.as_slice() else { return Err(invalid("expected one Original fee input")) };
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || !tx.payload.starts_with(qf1_original_carrier::TAG)
        || !tx.id_is_current()
        || tx.outputs.len() != 1
        || input.signature_script.is_empty()
        || entry.block_daa_score > daa
        || entry.is_coinbase && entry.block_daa_score.checked_add(maturity).is_none_or(|m| m > daa)
    {
        return Err(invalid("invalid or immature Original relay payment"));
    }
    Ok(input.previous_outpoint)
}

fn check_signed(
    params: &Params,
    quote: &FastJobOriginalFunding,
    parent: Hash64,
    offer: Hash64,
    key: &[u8; MLDSA87_PUBKEY_LEN],
    tx: &Transaction,
    entry: UtxoEntry,
) -> io::Result<()> {
    if quote.parent != parent || quote.offer != offer || tx.inputs.len() != 1 {
        return Err(invalid("Original relay quote belongs to another parent or offer"));
    }
    let carrier = PopulatedTransaction::new(tx, vec![entry]);
    quote.verify_transaction(params, &carrier).map_err(|_| invalid("invalid Original relay invoice"))?;
    if authenticated_first_payer_key(&carrier) != Some((quote.payer, key)) {
        return Err(invalid("Original fee requires its dedicated ALL payer"));
    }
    Ok(())
}

/// Shared by holder preparation, retries, relay and the pre-draw check.
/// Historical settlement reopens the original parent through its own proof.
pub(super) fn selected(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    daa: u64,
    input: TransactionOutpoint,
) -> io::Result<Option<AcceptedJobOfferV1>> {
    let point = state.last_point().ok_or_else(|| pending_error("missing Original relay parent"))?;
    if point.block != parent || point.daa_score > daa {
        return Err(pending_error("Original relay parent changed"));
    }
    let rules = params.palw_tb1_carriage.filter(|r| r.per_edge()).ok_or_else(|| invalid("no W12 relay contract"))?;
    if !params.isolated_gc2_profile_at(daa).is_some_and(|p| p.manifest().version == 2) {
        return Err(invalid("Original relay requires active GC2 v2"));
    }
    state.tb1_selected_position(params.genesis.hash, rules.id())?;
    let route = state.kernel_route_state_v1().ok_or_else(|| pending_error("missing Original relay state"))?;
    let Some(raw) = route.aux.get(&(TABLE, fee_key(input))) else { return Ok(None) };
    let id: Hash64 = borsh::from_slice(raw)?;
    let row = state.fast_cycle_offer(id)?.ok_or_else(|| invalid("missing Original fee owner"))?;
    let JobPhaseV1::ExecBound { close, .. } = row.phase else { return Ok(None) };
    if row.offer.original_fee.input != input
        || row.original_fee_paid.is_some()
        || row.original_fee_released
        || route.aux.get(&(TABLE, key(ACTIVE, id))).map(|v| borsh::from_slice::<Hash64>(v)).transpose()? != Some(row.offer.lease)
        || read_pending(state, id)?.is_some()
        || state.external_payout_reserved(&input)?
        || route.aux.contains_key(&(TABLE, moe3_award::funding_owner_key(input)))
        || state.non_job_payment_conflicts(&[input])?
        || direct::funding::read(params, state, daa)?.points().contains(&input)
    {
        return Ok(None);
    }
    let Some(cert) = state.execution_certificate_block(close)? else { return Ok(None) };
    if !native.palw_gc2_checked_ancestor_v1(cert, parent)? {
        return Err(invalid("Original certificate off selected path"));
    }
    Ok(Some(row))
}

/// Resolve from the exact outpoint index, never a caller-provided offer,
/// template marker, or a permit inferred from a matching signature alone.
pub fn relay_original(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    parent: Hash64,
    daa: u64,
    tx: &Transaction,
    entry: UtxoEntry,
) -> io::Result<()> {
    let input = live_input(tx, &entry, daa, params.coinbase_spend_maturity())?;
    let row = selected(params, native, state, parent, daa, input)?.ok_or_else(|| invalid("no active exclusive Original fee lock"))?;
    let id = row.id();
    let quote = quote_at(params, native, state, id, &tx.payload, input, QuoteScope::SelectedParent)?
        .ok_or_else(|| invalid("Original relay outside its signed funding window"))?;
    check_signed(params, &quote, parent, id, &row.offer.original_fee.payer_key, tx, entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hashing::{
            sighash::{Mldsa87SigHashReusedValuesUnsync, calc_mldsa87_signature_hash},
            sighash_type::SIG_HASH_ALL,
        },
        mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_spk},
        palw_gc2::{original::OriginalAnnex, runtime::OriginalBinding},
        pq_accounts::auth_limits::Block as Meter,
        tx::{TransactionInput, TransactionOutput},
    };
    use libcrux_ml_dsa::ml_dsa_87::portable as ml;

    // Real ALL payment over a framed packet. The owner and annex frames
    // only exercise sizing here. They are never admitted by this fixture.
    #[test]
    fn w12_original_relay_requires_live_exact_signed_invoice_before_full_admission() {
        let h = Hash64::from_u64_word;
        let params = crate::config::params::palw_t12_shipped_params();
        let key = ml::generate_key_pair([45; 32]);
        let pk: &[u8; MLDSA87_PUBKEY_LEN] = key.verification_key.as_ref();
        let payer = kaspa_hashes::blake2b_512_address_payload(pk);
        let script = p2pkh_mldsa87_spk(&payer.as_bytes());
        let entry = UtxoEntry::new(100_000_000, script.clone(), 10, true);
        let input = TransactionOutpoint::new(h(11), 0);
        let payload = Qf1OriginalCarrier {
            body: &[7; qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES],
            signature: &[8; MLDSA87_SIGNATURE_LEN],
            gc2: Some(OriginalAnnex {
                binding: OriginalBinding {
                    version: 1,
                    execution_context: h(1),
                    attempt: h(2),
                    work_key: h(3),
                    original: h(4),
                    body: h(5),
                },
                signature: &[6; MLDSA87_SIGNATURE_LEN],
                job_tokens: None,
            }),
        }
        .encode();
        let mut tx = Transaction::new(
            0,
            vec![TransactionInput::new(input, vec![], 0, 1)],
            vec![TransactionOutput::new(99_999_000, script.clone())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            payload,
        );
        assert!(live_input(&tx, &entry, 20, 10).is_err());
        let sighash = calc_mldsa87_signature_hash(
            &PopulatedTransaction::new(&tx, vec![entry.clone()]),
            0,
            SIG_HASH_ALL,
            &Mldsa87SigHashReusedValuesUnsync::new(),
        );
        let sig = ml::sign(&key.signing_key, sighash.as_byte_slice(), b"kaspa-pq-v2/tx/mldsa87", [19; 32]).unwrap();
        let witness = &mut tx.inputs[0].signature_script;
        witness.push(0x4d);
        witness.extend_from_slice(&((MLDSA87_SIGNATURE_LEN + 1) as u16).to_le_bytes());
        witness.extend_from_slice(sig.as_ref());
        witness.extend_from_slice(&[SIG_HASH_ALL.to_u8(), 0x4d]);
        witness.extend_from_slice(&(MLDSA87_PUBKEY_LEN as u16).to_le_bytes());
        witness.extend_from_slice(pk);
        tx.finalize();
        let mut meter = Meter::default();
        meter.reserve_native(&tx).unwrap();
        meter.reserve_ml_recheck(&tx, 1).unwrap();
        assert_eq!(meter.used().checks, 4);
        let quote = FastJobOriginalFunding {
            parent: h(7),
            offer: h(8),
            claim: h(4),
            payload: digest(&tx.payload),
            payer,
            input,
            amount: entry.amount,
            maximum_fee: 1000,
            envelope: NativeCarrierEnvelopeV22 {
                max_payload_bytes: tx.payload.len() as u64,
                max_inputs: 1,
                max_outputs: 1,
                max_signature_script_bytes: tx.inputs[0].signature_script.len() as u64,
                max_output_script_bytes: script.script().len() as u64,
                max_sig_ops: 1,
                max_storage_mass: params.max_block_mass,
            },
        };
        let check = |tx: &Transaction| check_signed(&params, &quote, h(7), h(8), pk, tx, entry.clone());
        assert_eq!(live_input(&tx, &entry, 20, 10).unwrap(), input);
        assert!(live_input(&tx, &entry, 19, 10).is_err());
        assert!(live_input(&tx, &entry, u64::MAX, u64::MAX).is_err());
        check(&tx).unwrap();
        assert!(check_signed(&params, &quote, h(9), h(8), pk, &tx, entry.clone()).is_err());
        assert!(check_signed(&params, &quote, h(7), h(9), pk, &tx, entry.clone()).is_err());
        assert!(check_signed(&params, &quote, h(7), h(8), &[1; MLDSA87_PUBKEY_LEN], &tx, entry.clone()).is_err());
        for i in 0..6 {
            let mut bad = tx.clone();
            match i {
                0 => bad.inputs[0].signature_script[4] ^= 1,
                1 => bad.inputs[0].signature_script[3 + MLDSA87_SIGNATURE_LEN] ^= 1,
                2 => bad.outputs[0].value += 1, // still in budget, no valid signature
                3 => bad.inputs[0].previous_outpoint.index += 1,
                4 => bad.payload[9] ^= 1,
                _ => bad.inputs.push(tx.inputs[0].clone()),
            }
            bad.finalize();
            assert!(check(&bad).is_err());
        }
    }
}
