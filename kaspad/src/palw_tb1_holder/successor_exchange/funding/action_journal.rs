//! Non-rollback funded-action records used by the resident holder.
//! The caller owns the holder-directory lease for this entire operation.
use super::{bounded_packet, invalid};
use kaspa_consensus_core::{Hash64, tx::Transaction};
use kaspa_pq_validator_core::palw_carrier::PreparedFeeCarrier;
use libcrux_ml_dsa::ml_dsa_87;
use std::{io, path::Path};

pub(super) mod relay;

const MAX_SIGNED_BYTES: usize = 16 << 20;
const MAX_SENDS: usize = 5;
const BACKOFF_MS: [u64; 4] = [1_000, 2_000, 4_000, 8_000];

fn digest(bytes: &[u8]) -> [u8; 64] {
    *blake2b_simd::blake2b(bytes).as_array()
}
fn uncertain(reason: &str) -> io::Error {
    invalid(&format!("SigningStateUncertain: {reason}"))
}
fn signed_record(tx: &Transaction) -> io::Result<Vec<u8>> {
    let bytes = borsh::to_vec(tx)?;
    if bytes.len() > MAX_SIGNED_BYTES - 64 {
        return Err(invalid("funded action exceeds its signed-byte budget"));
    }
    Ok([digest(&bytes).as_slice(), bytes.as_slice()].concat())
}
fn decode_signed(bytes: &[u8], prepared: &PreparedFeeCarrier) -> io::Result<Transaction> {
    let (expected, body) = bytes.split_first_chunk::<64>().ok_or_else(|| uncertain("truncated signed record"))?;
    if expected != &digest(body) {
        return Err(uncertain("signed record checksum differs"));
    }
    let tx = borsh::from_slice(body).map_err(|_| uncertain("signed transaction cannot be decoded"))?;
    prepared.verify_signed(&tx).map_err(|_| uncertain("stored signature or original funding envelope differs"))?;
    Ok(tx)
}

// A nonblocking file operation is never a temporary absence of a native
// coin. Keep the cause, but do not let a fresh quote skip a journal failure.
pub(super) fn journal_error(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::WouldBlock { io::Error::other(error) } else { error }
}

/// Inspect a reserved action under the holder writer lease, without signing,
/// migrating legacy packets or authorizing dispatch. Only an untouched pair
/// of paths represents a reservation which has not reached Intent.
pub(super) fn read_original(root: &Path, action: Hash64, binding: Hash64) -> io::Result<Option<Transaction>> {
    let intent = bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64).map_err(journal_error)?;
    let signed = bounded_packet(&root.join(format!("funded-action-{action}.signed")), MAX_SIGNED_BYTES).map_err(journal_error)?;
    if intent.is_none() && signed.is_none() {
        return Ok(None);
    }
    if intent.as_deref() != Some(binding.as_byte_slice()) {
        return Err(uncertain("missing or changed original funding intent"));
    }
    let raw = signed.ok_or_else(|| uncertain("intent exists but signed bytes are missing"))?;
    let (checksum, wire) = raw.split_first_chunk::<64>().ok_or_else(|| uncertain("truncated signed record"))?;
    if checksum != &digest(wire) {
        return Err(uncertain("signed record checksum differs"));
    }
    let tx: Transaction = borsh::from_slice(wire).map_err(|_| uncertain("signed transaction cannot be decoded"))?;
    if !tx.id_is_current() || signed_record(&tx)? != raw {
        return Err(uncertain("signed transaction differs from its canonical bytes"));
    }
    Ok(Some(tx))
}

/// Reconnect and ordinary publication both require the exact payment
/// originally signed by this scope. A transaction ID alone omits witnesses.
pub(super) fn require_original(root: &Path, action: Hash64, binding: Hash64, tx: &Transaction) -> io::Result<()> {
    let intent = bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64)?;
    let original = bounded_packet(&root.join(format!("funded-action-{action}.signed")), MAX_SIGNED_BYTES)?;
    if intent.as_deref() != Some(binding.as_byte_slice()) || original.as_deref() != Some(signed_record(tx)?.as_slice()) {
        return Err(uncertain("TB1 resend differs from the original signed payment or intent"));
    }
    Ok(())
}

/// Re-carry only the exact signed member of the original group. Recovery
/// cannot create intents, migrate legacy outboxes, reserve sources or sign.
pub(in crate::palw_tb1_holder) fn restore_group_member(
    root: &Path,
    action: Hash64,
    binding: &[u8],
    prepared: &PreparedFeeCarrier,
    expected: &Transaction,
) -> io::Result<Transaction> {
    let intent = bounded_packet(&root.join(format!("funded-action-{action}.intent")), 64)
        .map_err(|_| uncertain("group member intent unreadable"))?
        .ok_or_else(|| uncertain("group member intent missing"))?;
    if intent.as_slice() != digest(binding) {
        return Err(uncertain("original action authority changed"));
    }
    let signed = bounded_packet(&root.join(format!("funded-action-{action}.signed")), MAX_SIGNED_BYTES)
        .map_err(|_| uncertain("group member signed bytes unreadable"))?
        .ok_or_else(|| uncertain("group member signed bytes missing"))?;
    let tx = decode_signed(&signed, prepared)?;
    if signed != signed_record(expected).map_err(|_| uncertain("expected group member cannot be encoded"))? {
        return Err(uncertain("signed bytes differ from original group member"));
    }
    Ok(tx)
}

/// Bind the original native context before signing. Recovered intent without
/// exact Signed bytes stops. A complete old outbox migrates without signing.
pub(in crate::palw_tb1_holder) fn sign_once(
    root: &Path,
    action: Hash64,
    binding: &[u8],
    legacy_name: &str,
    legacy_reserved: bool,
    prepared: &PreparedFeeCarrier,
    payer: &ml_dsa_87::MLDSA87KeyPair,
    reserve_sources: impl FnOnce() -> io::Result<()>,
) -> io::Result<Transaction> {
    sign_checked(root, action, binding, legacy_name, legacy_reserved, prepared, payer, || Ok(()), reserve_sources)
}

/// The caller has already durably reserved the exact binding and inputs.
/// A read-only check of the selected view may race a new tip. Run it before
/// creating Intent, so a stale read cannot strand an unsigned reservation.
/// Never use this path for callbacks which create legacy input locks.
pub(in crate::palw_tb1_holder) fn sign_reserved(
    root: &Path,
    action: Hash64,
    binding: &[u8],
    legacy_name: &str,
    prepared: &PreparedFeeCarrier,
    payer: &ml_dsa_87::MLDSA87KeyPair,
    check_view: impl FnOnce() -> io::Result<()>,
) -> io::Result<Transaction> {
    sign_checked(root, action, binding, legacy_name, false, prepared, payer, check_view, || Ok(()))
}

pub(super) fn sign_checked(
    root: &Path,
    action: Hash64,
    binding: &[u8],
    legacy_name: &str,
    legacy_reserved: bool,
    prepared: &PreparedFeeCarrier,
    payer: &ml_dsa_87::MLDSA87KeyPair,
    check_view: impl FnOnce() -> io::Result<()>,
    reserve_sources: impl FnOnce() -> io::Result<()>,
) -> io::Result<Transaction> {
    sign_using(root, action, binding, legacy_name, legacy_reserved, prepared, check_view, reserve_sources,
        || prepared.sign(payer).map_err(io::Error::other))
}

// The fresh signature operation runs only after the durable intent and
// any input locks. Replay, including legacy migration, never calls it.
fn sign_using(
    root: &Path,
    action: Hash64,
    binding: &[u8],
    legacy_name: &str,
    legacy_reserved: bool,
    prepared: &PreparedFeeCarrier,
    check_view: impl FnOnce() -> io::Result<()>,
    reserve_sources: impl FnOnce() -> io::Result<()>,
    fresh: impl FnOnce() -> io::Result<Transaction>,
) -> io::Result<Transaction> {
    let intent_name = format!("funded-action-{action}.intent");
    let signed_name = format!("funded-action-{action}.signed");
    let expected = digest(binding);
    let intent = bounded_packet(&root.join(&intent_name), 64)?;
    let signed = bounded_packet(&root.join(&signed_name), MAX_SIGNED_BYTES)?;
    if let Some(intent) = intent {
        if intent.as_slice() != expected {
            return Err(uncertain("original action authority changed"));
        }
        let signed = signed.ok_or_else(|| uncertain("intent exists but signed bytes are missing"))?;
        let tx = decode_signed(&signed, prepared)?;
        // Recheck the live source context and restore only reservation records
        // proven by the exact verified Signed bytes. This never invokes sign.
        check_view()?;
        reserve_sources()?;
        return Ok(tx);
    }
    if signed.is_some() {
        return Err(uncertain("signed bytes have no durable intent"));
    }
    let restored = if let Some(bytes) = bounded_packet(&root.join(legacy_name), MAX_SIGNED_BYTES)? {
        let tx = borsh::from_slice(&bytes).map_err(|_| uncertain("legacy signed outbox cannot be decoded"))?;
        prepared.verify_signed(&tx).map_err(|_| uncertain("legacy signature or funding envelope differs"))?;
        Some(tx)
    } else {
        if legacy_reserved {
            return Err(uncertain("legacy input reservation lost its signed bytes"));
        }
        None
    };
    check_view()?;
    super::super::retain_once(root, &intent_name, &expected)?;
    reserve_sources()?;
    let tx = match restored {
        Some(tx) => tx,
        None => fresh()?,
    };
    // A relay-enabled KEY can already have a durable public original.
    // All other transactions first become durable here.
    super::super::retain_once(root, &signed_name, &signed_record(&tx)?)?;
    super::super::retain_once(root, legacy_name, &borsh::to_vec(&tx)?)?;
    Ok(tx)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::palw_tb1_holder) enum SendPermit {
    Ready,
    Backoff,
    Exhausted,
}

/// Reserve each send before network exposure. Restart or a submit timeout
/// cannot reset its budget. Local time only throttles retry; every preparation
/// and dispatch also checks the original native duty and deadline.
pub(in crate::palw_tb1_holder) fn reserve_send(root: &Path, tx: &Transaction, now_ms: u64) -> io::Result<SendPermit> {
    reserve_batch(root, &[tx], now_ms)
}

/// Material replies and their references are dispatched as one group. Inspect
/// every retry budget before consuming any; a pending partner cannot consume
/// the other transaction's retry quota on each idle poll.
pub(in crate::palw_tb1_holder) fn reserve_batch(root: &Path, transactions: &[&Transaction], now_ms: u64) -> io::Result<SendPermit> {
    reserve_group(root, transactions, now_ms, 2)
}

pub(in crate::palw_tb1_holder) fn reserve_group(
    root: &Path, transactions: &[&Transaction], now_ms: u64, maximum_members: u64,
) -> io::Result<SendPermit> {
    if transactions.is_empty() || transactions.len() as u64 > maximum_members {
        return Err(invalid("invalid bounded funded send group"));
    }
    let mut records = Vec::new();
    for tx in transactions {
        match inspect_send(root, tx, now_ms)? {
            (SendPermit::Ready, Some(name)) if !records.contains(&name) => records.push(name),
            (SendPermit::Backoff, _) => return Ok(SendPermit::Backoff),
            (SendPermit::Exhausted, _) => return Ok(SendPermit::Exhausted),
            _ => return Err(uncertain("duplicate or inconsistent funded send group")),
        }
    }
    for name in records {
        super::super::retain_once(root, &name, &now_ms.to_le_bytes())?;
    }
    Ok(SendPermit::Ready)
}

/// A stale packet must not monopolize publication during backoff or after
/// exhaustion. This inspection spends no retry. reserve_group remains mandatory.
pub(in crate::palw_tb1_holder) fn group_ready(root: &Path, transactions: &[Transaction], now_ms: u64) -> io::Result<bool> {
    let mut ready = !transactions.is_empty();
    for tx in transactions {
        ready &= inspect_send(root, tx, now_ms)?.0 == SendPermit::Ready;
    }
    Ok(ready)
}

/// Selection uses the same Holder root as reserve_funded_send, even
/// for an additional successor with a separate signing directory. Skip a
/// throttled candidate without reserving a send or releasing its input.
pub(super) fn publication_candidate(root: &Path, tx: Transaction, now_ms: u64, exhausted: impl FnOnce()) -> io::Result<Option<Transaction>> {
    match inspect_send(root, &tx, now_ms)?.0 {
        SendPermit::Ready => Ok(Some(tx)),
        SendPermit::Backoff => Ok(None),
        SendPermit::Exhausted => {
            exhausted();
            Ok(None)
        }
    }
}

fn inspect_send(root: &Path, tx: &Transaction, now_ms: u64) -> io::Result<(SendPermit, Option<String>)> {
    let bytes = borsh::to_vec(tx)?;
    if bytes.len() > MAX_SIGNED_BYTES - 64 {
        return Err(invalid("funded action exceeds its send-byte budget"));
    }
    inspect_send_id(root, Hash64::from_bytes(digest(&bytes)), now_ms)
}

pub(in crate::palw_tb1_holder) fn reserve_worker_send(root: &Path, bytes: &[u8], now_ms: u64) -> io::Result<SendPermit> {
    if bytes.len() > 8192 && crate::palw_tb1_holder::minimal_wire::Kind::from_frame(bytes).is_err() {
        return Err(invalid("worker send exceeds its finite wire budget"));
    }
    // The existing journal identity is over domain || exact frame. Avoid a
    // second full-sized allocation for the owner's canonical facts.
    let mut hash = blake2b_simd::Params::new().hash_length(64).to_state();
    hash.update(b"MISAKA/worker-send/v1").update(bytes);
    let id = Hash64::from_bytes(*hash.finalize().as_array());
    let (permit, name) = inspect_send_id(root, id, now_ms)?;
    if let Some(name) = name {
        super::super::retain_once(root, &name, &now_ms.to_le_bytes())?;
    }
    Ok(permit)
}

fn inspect_send_id(root: &Path, id: Hash64, now_ms: u64) -> io::Result<(SendPermit, Option<String>)> {
    inspect_limited(root, id, now_ms, MAX_SENDS)
}

// The preapproved relay owns two of the five original attempts. Both holders
// retain the ordinary witness-bound send journal under their exclusive lease.
#[derive(Clone, Copy)]
pub(in crate::palw_tb1_holder) enum KeySender { Primary, Relay }

pub(in crate::palw_tb1_holder) fn key_permit(
    root: &Path, tx: &Transaction, now_ms: u64, sender: KeySender, reserve: bool,
) -> io::Result<SendPermit> {
    let bytes = borsh::to_vec(tx)?;
    if bytes.len() > MAX_SIGNED_BYTES - 64 {
        return Err(invalid("KEY exceeds its finite relay budget"));
    }
    let limit = match sender { KeySender::Primary => MAX_SENDS - 2, KeySender::Relay => 2 };
    let (permit, name) = inspect_limited(root, Hash64::from_bytes(digest(&bytes)), now_ms, limit)?;
    if reserve && let Some(name) = name {
        super::super::retain_once(root, &name, &now_ms.to_le_bytes())?;
    }
    Ok(permit)
}

fn inspect_limited(root: &Path, id: Hash64, now_ms: u64, limit: usize) -> io::Result<(SendPermit, Option<String>)> {
    let mut used = 0;
    let mut previous = None;
    let mut missing = false;
    for index in 0..MAX_SENDS {
        match bounded_packet(&root.join(format!("funded-send-{id}-{index}")), 8)? {
            Some(raw) => {
                if missing {
                    return Err(uncertain("send journal contains a gap"));
                }
                let at = u64::from_le_bytes(raw.as_slice().try_into().map_err(|_| uncertain("truncated send journal"))?);
                if previous.is_some_and(|before| at < before) {
                    return Err(uncertain("send journal clock regressed"));
                }
                previous = Some(at);
                used += 1;
            }
            None => missing = true,
        }
    }
    if used >= limit {
        return Ok((SendPermit::Exhausted, None));
    }
    if let Some(previous) = previous
        && now_ms.checked_sub(previous).is_none_or(|elapsed| elapsed < BACKOFF_MS[used - 1])
    {
        return Ok((SendPermit::Backoff, None));
    }
    Ok((SendPermit::Ready, Some(format!("funded-send-{id}-{used}"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        config::Config,
        tx::{TransactionOutpoint, UtxoEntry},
    };
    use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier;

    #[test]
    fn relay_and_primary_keep_one_budget_after_reopening_their_journals() {
        let tx = Transaction::new(0, vec![], vec![], 0,
            kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![7; 42]);
        let mut total = 0;
        for (sender, limit) in [(KeySender::Primary, 3), (KeySender::Relay, 2)] {
            let dir = tempfile::tempdir().unwrap();
            for attempt in 0..limit {
                let now = 20_000 * (attempt + 1);
                assert_eq!(key_permit(dir.path(), &tx, now, sender, false).unwrap(), SendPermit::Ready);
                assert_eq!(key_permit(dir.path(), &tx, now, sender, true).unwrap(), SendPermit::Ready);
                total += 1;
            }
            assert_eq!(key_permit(dir.path(), &tx, 200_000, sender, false).unwrap(), SendPermit::Exhausted);
            assert_eq!(key_permit(dir.path(), &tx, 200_001, sender, true).unwrap(), SendPermit::Exhausted);
        }
        assert_eq!(total, MAX_SENDS);
    }

    #[test]
    fn owner_facts_use_original_send_id_and_one_finite_retry_budget() {
        use crate::palw_tb1_holder::minimal_wire::Kind;
        use kaspa_consensus_core::palw_minimal_review_v1::miner::MINER_ADMISSION_TAG;
        let dir = tempfile::tempdir().unwrap();
        let mut payload = MINER_ADMISSION_TAG.to_vec();
        payload.resize(9_000, 3);
        let frame = Kind::Miner.encode(&payload, 9_000).unwrap();
        let old_id = Hash64::from_bytes(digest(&[b"MISAKA/worker-send/v1".as_slice(), &frame].concat()));
        let first = dir.path().join(format!("funded-send-{old_id}-0"));
        assert_eq!(reserve_worker_send(dir.path(), &frame, 10).unwrap(), SendPermit::Ready);
        assert_eq!(std::fs::read(first).unwrap(), 10u64.to_le_bytes());
        assert_eq!(reserve_worker_send(dir.path(), &frame, 11).unwrap(), SendPermit::Backoff);
        for at in [1_010, 3_010, 7_010, 15_010] {
            assert_eq!(reserve_worker_send(dir.path(), &frame, at).unwrap(), SendPermit::Ready);
        }
        assert_eq!(reserve_worker_send(dir.path(), &frame, 50_000).unwrap(), SendPermit::Exhausted);
        let mut bad = frame;
        bad[..4].copy_from_slice(b"TGC6");
        assert!(reserve_worker_send(dir.path(), &bad, 50_000).is_err());
    }

    fn fixture() -> (ml_dsa_87::MLDSA87KeyPair, PreparedFeeCarrier) {
        fixture_for_output(0)
    }

    fn fixture_for_output(index: u32) -> (ml_dsa_87::MLDSA87KeyPair, PreparedFeeCarrier) {
        let key = ml_dsa_87::generate_key_pair([43; 32]);
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice()).as_bytes(),
        );
        let entry = UtxoEntry::new(10_000_000, script, 1, false);
        let config = Config::new(kaspa_consensus_core::config::params::palw_t12_shipped_params());
        let prepared = prepare_holder_carrier(
            &config,
            &key.verification_key,
            TransactionOutpoint::new(Hash64::from_u64_word(91), index),
            &entry,
            b"journal-test".to_vec(),
            1_000_000,
        )
        .unwrap();
        (key, prepared)
    }

    #[test]
    fn restart_reuses_verified_bytes_and_never_reopens_signing() {
        let dir = tempfile::tempdir().unwrap();
        let (key, prepared) = fixture();
        let action = Hash64::from_u64_word(1);
        let first = sign_once(dir.path(), action, b"original", "old.borsh", false, &prepared, &key, || Ok(())).unwrap();
        let binding = Hash64::from_bytes(digest(b"original"));
        require_original(dir.path(), action, binding, &first).unwrap();
        assert!(require_original(dir.path(), action, Hash64::default(), &first).is_err());
        let mut changed = first.clone();
        changed.inputs[0].signature_script[0] ^= 1;
        assert!(require_original(dir.path(), action, binding, &changed).is_err());
        let checked = std::cell::Cell::new(false);
        let second = sign_once(dir.path(), action, b"original", "old.borsh", true, &prepared, &key, || {
            checked.set(true);
            Ok(())
        })
        .unwrap();
        assert!(checked.get());
        assert_eq!(borsh::to_vec(&first).unwrap(), borsh::to_vec(&second).unwrap());
        assert!(sign_once(dir.path(), action, b"changed", "old.borsh", true, &prepared, &key, || Ok(())).is_err());
    }

    #[test]
    fn observing_a_reservation_distinguishes_pre_intent_from_a_lost_original() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (key, prepared) = fixture();
        let action = Hash64::from_u64_word(5);
        let binding = Hash64::from_bytes(digest(b"original"));
        let intent = root.join(format!("funded-action-{action}.intent"));
        let signed = root.join(format!("funded-action-{action}.signed"));
        let read = || read_original(root, action, binding);
        let reject = || assert!(read().unwrap_err().to_string().contains("SigningStateUncertain"));
        assert!(read().unwrap().is_none());
        let tx = sign_once(root, action, b"original", "old.borsh", false, &prepared, &key, || Ok(())).unwrap();
        let bytes = std::fs::read(&signed).unwrap();
        assert_eq!(signed_record(&read().unwrap().unwrap()).unwrap(), bytes);
        assert!(read_original(root, action, Hash64::default()).is_err());
        std::fs::remove_file(&signed).unwrap();
        reject();
        assert!(!signed.exists());
        assert_eq!(std::fs::read(&intent).unwrap().as_slice(), binding.as_byte_slice());
        let mut corrupt = bytes.clone();
        corrupt[0] ^= 1;
        std::fs::write(&signed, corrupt).unwrap();
        reject();
        std::fs::write(&signed, &bytes).unwrap();
        std::fs::remove_file(&intent).unwrap();
        reject();
        assert!(!intent.exists());
        assert_eq!(std::fs::read(&signed).unwrap(), signed_record(&tx).unwrap());
    }

    #[test]
    fn group_restore_requires_exact_signed_bytes_and_original_intent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (key, prepared) = fixture();
        let action = Hash64::from_u64_word(5);
        let saved = sign_once(root, action, b"original", "old.borsh", false, &prepared, &key, || Ok(())).unwrap();
        let restore = |binding: &[u8], expected: &Transaction| restore_group_member(root, action, binding, &prepared, expected);
        let restored = restore(b"original", &saved).unwrap();
        assert_eq!(borsh::to_vec(&saved).unwrap(), borsh::to_vec(&restored).unwrap());
        let rejects = |binding: &[u8], expected: &Transaction| {
            assert!(restore(binding, expected).unwrap_err().to_string().contains("SigningStateUncertain"));
        };
        rejects(b"changed", &saved);
        let mut altered = saved.clone();
        altered.inputs[0].signature_script[10] ^= 1;
        rejects(b"original", &altered);
        let signed = root.join(format!("funded-action-{action}.signed"));
        std::fs::write(&signed, signed_record(&altered).unwrap()).unwrap();
        rejects(b"original", &altered);
        std::fs::remove_file(&signed).unwrap();
        rejects(b"original", &saved);
        assert!(!signed.exists());
        std::fs::write(&signed, signed_record(&saved).unwrap()).unwrap();
        let intent = root.join(format!("funded-action-{action}.intent"));
        std::fs::remove_file(&intent).unwrap();
        rejects(b"original", &saved);
        assert!(!intent.exists());
    }

    #[test]
    fn dag_stale_group_probe_never_spends_or_resets_retry_budget() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (key, prepared) = fixture();
        let tx = prepared.sign(&key).unwrap();
        let txs = std::slice::from_ref(&tx);
        for attempt in 0..MAX_SENDS {
            let now = 10_000 * (attempt as u64 + 1);
            for _ in 0..3 { assert!(group_ready(root, txs, now).unwrap()); }
            assert_eq!(reserve_group(root, &[&tx], now, 1).unwrap(), SendPermit::Ready);
            assert!(!group_ready(root, txs, now).unwrap());
        }
        assert!(!group_ready(root, txs, u64::MAX).unwrap());
        assert_eq!(reserve_group(root, &[&tx], u64::MAX, 1).unwrap(), SendPermit::Exhausted);
    }

    #[test]
    fn stale_reserved_view_retries_before_intent_and_never_replaces_signed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (key, prepared) = fixture();
        let action = Hash64::from_u64_word(7);
        let intent = root.join(format!("funded-action-{action}.intent"));
        let signed = root.join(format!("funded-action-{action}.signed"));
        let submit = |live: bool| {
            sign_reserved(root, action, b"binding", "role.borsh", &prepared, &key, || {
                if live { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
            })
        };
        assert_eq!(submit(false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(!intent.exists() && !signed.exists() && !root.join("role.borsh").exists());
        let tx = submit(true).unwrap();
        assert_eq!(submit(false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(borsh::to_vec(&submit(true).unwrap()).unwrap(), borsh::to_vec(&tx).unwrap());
        assert!(sign_reserved(root, action, b"other", "role.borsh", &prepared, &key, || panic!()).is_err());
        std::fs::remove_file(signed).unwrap();
        assert!(submit(true).unwrap_err().to_string().contains("SigningStateUncertain"));
    }

    #[test]
    fn stale_ordinary_fee_never_creates_intent_or_locks_a_source() {
        let dir = tempfile::tempdir().unwrap();
        let (key, prepared) = fixture();
        let action = Hash64::from_u64_word(17);
        let submit = |live: bool| {
            sign_checked(dir.path(), action, b"binding", "role.borsh", false, &prepared, &key,
                || if live { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) },
                || super::super::super::retain_once(dir.path(), "source", b"lock"))
        };
        assert_eq!(submit(false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        let tx = submit(true).unwrap();
        assert!(dir.path().join("source").is_file());
        assert_eq!(submit(false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(borsh::to_vec(&tx).unwrap(), borsh::to_vec(&submit(true).unwrap()).unwrap());
    }

    #[test]
    fn crash_after_intent_stops_without_a_replacement_signature() {
        let dir = tempfile::tempdir().unwrap();
        let (key, prepared) = fixture();
        let action = Hash64::from_u64_word(2);
        assert!(
            sign_once(dir.path(), action, b"original", "old.borsh", false, &prepared, &key, || Err(io::Error::other(
                "simulated crash before signing"
            )))
            .is_err()
        );
        let error =
            sign_once(dir.path(), action, b"original", "old.borsh", false, &prepared, &key, || panic!("uncertain action must stop"))
                .unwrap_err();
        assert!(error.to_string().contains("SigningStateUncertain"));
        assert!(!dir.path().join("old.borsh").exists());
    }

    #[test]
    fn legacy_complete_outbox_migrates_but_missing_bytes_stop() {
        let dir = tempfile::tempdir().unwrap();
        let (key, prepared) = fixture();
        let saved = prepared.sign(&key).unwrap();
        std::fs::write(dir.path().join("legacy.borsh"), borsh::to_vec(&saved).unwrap()).unwrap();
        let migrated =
            sign_once(dir.path(), Hash64::from_u64_word(3), b"legacy", "legacy.borsh", true, &prepared, &key, || Ok(())).unwrap();
        assert_eq!(borsh::to_vec(&saved).unwrap(), borsh::to_vec(&migrated).unwrap());
        assert!(
            sign_once(dir.path(), Hash64::from_u64_word(4), b"lost", "lost.borsh", true, &prepared, &key, || panic!(
                "lost signed bytes must stop"
            ))
            .is_err()
        );
    }

    #[test]
    fn successor_retry_yields_to_independent_role_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (key, prepared) = fixture();
        let successor = prepared.sign(&key).unwrap();
        let (key, prepared) = fixture_for_output(1);
        let other = prepared.sign(&key).unwrap();
        let reported = std::cell::Cell::new(false);
        let first_ready = |now| {
            for tx in [&successor, &other] {
                if let Some(candidate) = publication_candidate(root, tx.clone(), now, || reported.set(true)).unwrap() {
                    return borsh::to_vec(&candidate).unwrap();
                }
            }
            panic!("independent ROLE carrier never selected")
        };
        let original = borsh::to_vec(&successor).unwrap();
        let independent = borsh::to_vec(&other).unwrap();
        for now in [10_000, 11_000, 13_000, 17_000, 25_000] {
            assert_eq!(first_ready(now), original);
            assert!(!reported.get());
            assert_eq!(reserve_send(root, &successor, now).unwrap(), SendPermit::Ready);
            // Only the persisted send rows survive a restart.
            assert_eq!(first_ready(now - 1), independent);
            assert_eq!(first_ready(now + 1), independent);
        }
        assert_eq!(first_ready(u64::MAX), independent);
        assert!(reported.get());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), MAX_SENDS);
        assert_eq!(reserve_send(root, &successor, u64::MAX).unwrap(), SendPermit::Exhausted);
        assert_eq!(reserve_send(root, &other, 25_001).unwrap(), SendPermit::Ready);
    }

    #[test]
    fn exhausted_lease_and_pending_payment_leave_the_next_job_eligible() {
        // Only exercise the persisted send budget. No consensus or signing inputs.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let carrier = |body: &[u8]| {
            let mut tx = Transaction::default();
            tx.payload = body.to_vec();
            tx.finalize();
            tx
        };
        let lease = carrier(b"lease");
        let payment = carrier(b"service payment");
        let job = carrier(b"new paid job");
        for now in [10_000, 11_000, 13_000, 17_000, 25_000] {
            assert_eq!(reserve_send(root, &lease, now).unwrap(), SendPermit::Ready);
        }
        assert_eq!(reserve_send(root, &payment, 25_000).unwrap(), SendPermit::Ready);
        let next = |now| [&lease, &payment, &job].into_iter().find_map(|tx| {
            publication_candidate(root, tx.clone(), now, || assert_eq!(tx.id(), lease.id())).unwrap()
        }).unwrap().id();
        assert_eq!(next(25_001), job.id());
        assert_eq!(next(25_002), job.id());
        assert_eq!(next(26_000), payment.id());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), MAX_SENDS + 1);
    }

    #[test]
    fn retry_count_and_backoff_survive_restart_and_backward_clock() {
        let dir = tempfile::tempdir().unwrap();
        let (key, prepared) = fixture();
        let tx = prepared.sign(&key).unwrap();
        assert_eq!(reserve_send(dir.path(), &tx, 10_000).unwrap(), SendPermit::Ready);
        assert_eq!(reserve_send(dir.path(), &tx, 9_000).unwrap(), SendPermit::Backoff);
        assert_eq!(reserve_send(dir.path(), &tx, 10_999).unwrap(), SendPermit::Backoff);
        for now in [11_000, 13_000, 17_000, 25_000] {
            assert_eq!(reserve_send(dir.path(), &tx, now).unwrap(), SendPermit::Ready);
        }
        assert_eq!(reserve_send(dir.path(), &tx, 1_000_000).unwrap(), SendPermit::Exhausted);
    }

    #[test]
    fn resident_group_waits_without_charging_its_other_members() {
        let dir = tempfile::tempdir().unwrap();
        let (key, prepared) = fixture();
        let template = prepared.sign(&key).unwrap();
        let members: Vec<_> = (0..4).map(|ordinal| {
            let mut tx = template.clone();
            tx.payload.push(ordinal);
            tx.finalize();
            tx
        }).collect();
        let refs: Vec<_> = members.iter().collect();
        assert_eq!(reserve_send(dir.path(), refs[3], 10_000).unwrap(), SendPermit::Ready);
        for now in [10_100, 10_500, 10_999] {
            assert_eq!(reserve_group(dir.path(), &refs, now, 4).unwrap(), SendPermit::Backoff);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(reserve_group(dir.path(), &refs, 11_000, 4).unwrap(), SendPermit::Ready);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 5);
    }

    #[test]
    fn corrupt_signature_and_send_journal_gap_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let (key, prepared) = fixture();
        let mut tx = prepared.sign(&key).unwrap();
        tx.inputs[0].signature_script[10] ^= 1;
        assert!(prepared.verify_signed(&tx).is_err());
        let tx = prepared.sign(&key).unwrap();
        let id = Hash64::from_bytes(digest(&borsh::to_vec(&tx).unwrap()));
        std::fs::write(dir.path().join(format!("funded-send-{id}-1")), 1u64.to_le_bytes()).unwrap();
        assert!(publication_candidate(dir.path(), tx.clone(), 10_000, || panic!("journal gap treated as exhaustion")).is_err());
        assert!(reserve_send(dir.path(), &tx, 10_000).is_err());
    }
}
