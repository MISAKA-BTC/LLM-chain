//! The first durable signed KEY is the relay envelope. An interrupted local
//! projection is recovered under the payer journal lock before change replay.
//! Recovery has no signing handle, no native submission path and no clock.
use super::super::super::{
    duty_keys::{Intent, key_relay},
    retain_once,
};
use super::super::autonomy_policy::{AutonomousOperationPolicyV1, Reservation, SourceClass};
use super::*;
use kaspa_consensus_core::tx::{TransactionOutpoint, UtxoEntry};
use kaspa_hashes::Hash;

const DOMAIN: &[u8] = b"MISAKA/resident-duty-key-funded/v1";
const BASIS: &[u8; 8] = b"TB1KRB01";
const MAX_BASIS: usize = 4096;
const MAX_KEY: usize = 65536;

pub(in crate::palw_tb1_holder::successor_exchange::funding) fn binding(
    genesis: Hash64,
    params: Hash,
    schedule: Hash,
    worker: Hash64,
    intent: &Intent,
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    cap: u64,
    unsigned: &Transaction,
) -> io::Result<Vec<u8>> {
    // Preserve the payer binding of previously issued KEY02 and KEY06 records.
    borsh::to_vec(&(DOMAIN, genesis, params, schedule, worker, intent, point, entry, cap, unsigned))
}

fn basis_name(action: Hash64) -> String {
    format!("elected-key-{action}.basis")
}
fn private_name(action: Hash64) -> String {
    format!("resident-duty-key-funded-{action}.borsh")
}

#[derive(borsh::BorshSerialize, borsh::BorshDeserialize)]
struct Basis {
    version: [u8; 8],
    approval: Hash64,
    intent: Intent,
    binding: [u8; 64],
    entry: UtxoEntry,
    cap: u64,
}

pub(in crate::palw_tb1_holder::successor_exchange::funding) fn sign(
    root: &Path,
    action: Hash64,
    original: &[u8],
    prepared: &PreparedFeeCarrier,
    payer: &ml_dsa_87::MLDSA87KeyPair,
    intent: &Intent,
    entry: &UtxoEntry,
    cap: u64,
    current: impl Fn() -> io::Result<()>,
    reservation: impl Fn() -> io::Result<Hash64>,
    publish: impl FnOnce(&Transaction) -> io::Result<()>,
) -> io::Result<(Transaction, Option<io::Result<()>>)> {
    let generation = intent.generation;
    let mut captured = None;
    let file = basis_name(action);
    let fresh = bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64)?.is_none();
    // Do all fallible preflight work before intent creation. Never re-sign
    // when the private intent was lost but another record survives.
    let context = if fresh {
        let approval = reservation()?;
        if bounded_packet(&root.join(&file), MAX_BASIS)?.is_some() || key_relay::retained(root, approval, generation)?.is_some() {
            return Err(uncertain("elected KEY original or basis predates its private intent"));
        }
        let basis = Basis { version: *BASIS, approval, intent: intent.clone(), binding: digest(original), entry: entry.clone(), cap };
        let bytes = borsh::to_vec(&basis)?;
        if bytes.len() > MAX_BASIS {
            return Err(invalid("oversized elected KEY payment basis"));
        }
        Some((basis, bytes))
    } else {
        None
    };
    let tx = sign_using(
        root,
        action,
        original,
        &private_name(action),
        false,
        prepared,
        &current,
        || Ok(()),
        || {
            let (basis, bytes) = context.ok_or_else(|| uncertain("KEY intent disappeared during payment"))?;
            retain_once(root, &file, &bytes)?;
            let tx = prepared.sign(payer).map_err(io::Error::other)?;
            // Nothing may cause the payer to sign again after this point. Even a
            // transient loss of the selected view must preserve its signed bytes.
            captured = Some((|| {
                prepared.verify_signed(&tx).map_err(io::Error::other)?;
                if reservation()? != basis.approval
                    || bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64)?.as_deref()
                        != Some(basis.binding.as_slice())
                {
                    return Err(uncertain("KEY reservation changed before relay publication"));
                }
                current()?;
                publish(&tx)
            })());
            Ok(tx)
        },
    )?;
    Ok((tx, captured))
}

/// Only the first signed write may precede the private receipt. Old records
/// without a basis retain their original fail-closed rules.
pub(in crate::palw_tb1_holder::successor_exchange::funding) fn restore(
    root: &Path,
    action: Hash64,
    reservation: Option<&Reservation>,
    payer: &ml_dsa_87::MLDSA87VerificationKey,
    terms: &AutonomousOperationPolicyV1,
    grant: Hash64,
    worker: Hash64,
    generation: u16,
    point: TransactionOutpoint,
) -> io::Result<()> {
    let Some(bytes) = bounded_packet(&root.join(basis_name(action)), MAX_BASIS)? else { return Ok(()) };
    let basis: Basis = borsh::from_slice(&bytes)?;
    let row = reservation.ok_or_else(|| uncertain("KEY basis lost its reservation"))?;
    if basis.version != *BASIS
        || basis.approval != grant
        || basis.intent.generation != generation
        || basis.binding.as_slice() != row.binding.as_byte_slice()
        || row.action != action
        || row.source_class != SourceClass::SpendableNative
        || row.sources != [point]
        || basis.entry.amount != row.input_sompi
        || row.fee_sompi > basis.cap
        || bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64)?.as_deref() != Some(row.binding.as_byte_slice())
    {
        return Err(uncertain("KEY basis differs from authorized input, fee, generation or intent"));
    }
    let signed = format!("funded-action-{action}.signed");
    let legacy = private_name(action);
    let private = bounded_packet(&root.join(&signed), MAX_KEY)?;
    let local = bounded_packet(&root.join(&legacy), MAX_KEY)?;
    if let Some(private) = private {
        let (check, body) = private.split_first_chunk::<64>().ok_or_else(|| uncertain("truncated primary KEY"))?;
        if check != &digest(body) || local.as_ref().is_some_and(|l| l.as_slice() != body) {
            return Err(uncertain("different private KEY originals"));
        }
        let tx: Transaction = borsh::from_slice(body)?;
        require_original(root, action, row.binding, &tx)?;
        verify_payment(&tx, &basis, payer, terms, worker, point, row)?;
        // The private write can also have succeeded during an outbox outage.
        if local.is_none() {
            retain_once(root, &legacy, body)?;
        }
        return Ok(());
    }
    if local.is_some() {
        return Err(uncertain("KEY signed receipt missing after private projection"));
    }
    // An incomplete attempt with no signed copy remains reserved. The normal
    // journal refuses to sign on the surviving intent; unrelated work can run.
    let Some((intent, tx)) = key_relay::retained(root, grant, generation)? else { return Ok(()) };
    if intent != basis.intent {
        return Err(uncertain("KEY outbox intent differs from its private reservation"));
    }
    verify_payment(&tx, &basis, payer, terms, worker, point, row)?;
    // These writes neither advance the attempt counter nor touch a ledger.
    super::original::store_signature(root, action, row.binding, &tx)?;
    retain_once(root, &legacy, &borsh::to_vec(&tx)?)
}

fn verify_payment(
    tx: &Transaction,
    basis: &Basis,
    payer: &ml_dsa_87::MLDSA87VerificationKey,
    terms: &AutonomousOperationPolicyV1,
    worker: Hash64,
    point: TransactionOutpoint,
    row: &Reservation,
) -> io::Result<()> {
    use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload;
    if !tx.id_is_current()
        || tx.inputs.len() != 1
        || tx.inputs[0].previous_outpoint != point
        || tx.outputs.len() != 1
        || basis.entry.amount.checked_sub(tx.outputs[0].value) != Some(row.fee_sompi)
        || p2pkh_mldsa87_payload(&basis.entry.script_public_key) != Some(terms.payer)
        || p2pkh_mldsa87_payload(&tx.outputs[0].script_public_key) != Some(terms.change_recipient)
        || borsh::to_vec(tx)?.len() as u64 != row.signed_bytes
    {
        return Err(uncertain("inconsistent elected KEY payment"));
    }
    let mut unsigned = tx.clone();
    unsigned.inputs[0].signature_script.clear();
    unsigned.finalize();
    let original = binding(
        terms.genesis,
        terms.consensus_params,
        terms.consensus_schedule,
        worker,
        &basis.intent,
        point,
        &basis.entry,
        basis.cap,
        &unsigned,
    )?;
    if digest(&original) != basis.binding {
        return Err(uncertain("payment differs from the reserved KEY binding"));
    }
    kaspa_pq_validator_core::palw_carrier::verify_retained_fee_carrier(unsigned, basis.entry.clone(), payer, tx)
        .map_err(|_| uncertain("invalid elected KEY payer signature"))
}
