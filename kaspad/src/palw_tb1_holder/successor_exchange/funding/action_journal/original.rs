//! Read-only recovery and the second, immutable copy of the pre-signing
//! decision. An intent or any evidence that outlived it forbids signing.
//! Neither a selected-chain rollback nor a retry deadline removes evidence.
use super::super::super::retain_once;
use super::*;
use borsh::{BorshDeserialize, BorshSerialize};

#[derive(Debug)]
pub(in crate::palw_tb1_holder) enum OriginalState {
    Unsigned,
    IntentOnly,
    Signed(Transaction),
    DispatchUnknown(Transaction),
}

// Older records have only .intent and .signed. New actions also pin the
// projection name, so restoring just a subset cannot turn them into a fresh
// signer. The witness seal binds the independent checksum to this action.
#[derive(BorshDeserialize, BorshSerialize)]
struct Guard {
    tag: [u8; 8],
    action: Hash64,
    binding: Hash64,
    projection: String,
}

fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && name != "." && name != ".." && !name.contains(['/', '\0'])
}

fn seal(action: Hash64, binding: Hash64, witness: &[u8; 64]) -> [u8; 64] {
    digest(&[b"PALW-SIGNED-1".as_slice(), action.as_byte_slice(), binding.as_byte_slice(), witness].concat())
}

fn canonical(body: &[u8]) -> io::Result<Transaction> {
    let tx: Transaction = borsh::from_slice(body).map_err(|_| uncertain("unreadable funded transaction"))?;
    if !tx.id_is_current() || borsh::to_vec(&tx)? != body {
        return Err(uncertain("noncanonical funded transaction"));
    }
    Ok(tx)
}

pub(super) fn store_signature(root: &Path, action: Hash64, binding: Hash64, tx: &Transaction) -> io::Result<()> {
    let record = signed_record(tx)?;
    let checksum = record.first_chunk::<64>().ok_or_else(|| uncertain("missing signature checksum"))?;
    retain_once(root, &format!("funded-action-{action}.witness"), &seal(action, binding, checksum)).map_err(journal_error)?;
    retain_once(root, &format!("funded-action-{action}.signed"), &record).map_err(journal_error)
}

fn inspect(root: &Path, action: Hash64, binding: Hash64, projection: Option<&str>) -> io::Result<OriginalState> {
    let read = |kind: &str, limit| bounded_packet(&root.join(format!("funded-action-{action}.{kind}")), limit).map_err(journal_error);
    let intent = read("intent", 64)?;
    let guard = read("guard", 512)?;
    let signed = read("signed", MAX_SIGNED_BYTES)?;
    let witness = read("witness", 64)?;
    if intent.is_none() && guard.is_none() && signed.is_none() && witness.is_none() {
        return Ok(OriginalState::Unsigned);
    }
    if intent.as_deref() != Some(binding.as_byte_slice()) {
        return Err(uncertain("missing or changed original funding intent"));
    }
    let guard = guard
        .as_deref()
        .map(|raw| {
            let (sum, body) = raw.split_first_chunk::<64>().ok_or_else(|| uncertain("truncated intent guard"))?;
            if sum != &digest(body) {
                return Err(uncertain("corrupt intent guard"));
            }
            let row: Guard = borsh::from_slice(body).map_err(|_| uncertain("malformed intent guard"))?;
            if row.tag != *b"PALWINT1"
                || row.action != action
                || row.binding != binding
                || !name_ok(&row.projection)
                || projection.is_some_and(|name| row.projection != name)
            {
                return Err(uncertain("changed signing context or original projection"));
            }
            Ok(row)
        })
        .transpose()?;
    let Some(signed) = signed else { return Ok(OriginalState::IntentOnly) };
    let (checksum, body) = signed.split_first_chunk::<64>().ok_or_else(|| uncertain("truncated signed record"))?;
    if checksum != &digest(body)
        || (guard.is_some() && witness.is_none())
        || witness.as_deref().is_some_and(|raw| raw != seal(action, binding, checksum))
    {
        return Err(uncertain("signed record checksum or original witness differs"));
    }
    let name = guard.as_ref().map(|g| g.projection.as_str()).or(projection);
    if let Some(name) = name
        && bounded_packet(&root.join(name), MAX_SIGNED_BYTES).map_err(journal_error)?.is_some_and(|raw| raw != body)
    {
        return Err(uncertain("different original payment projections"));
    }
    let tx = canonical(body)?;
    if super::dispatch::attempted(root, &tx)? { Ok(OriginalState::DispatchUnknown(tx)) } else { Ok(OriginalState::Signed(tx)) }
}

pub(in crate::palw_tb1_holder) fn original_state(root: &Path, action: Hash64, binding: Hash64) -> io::Result<OriginalState> {
    inspect(root, action, binding, None)
}

pub(super) fn sign_using(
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
    if !name_ok(legacy_name) {
        return Err(uncertain("invalid original projection name"));
    }
    let binding = Hash64::from_bytes(digest(binding));
    let verify =
        |tx: &Transaction| prepared.verify_signed(tx).map_err(|_| uncertain("stored signature or original funding envelope differs"));
    let tx = match inspect(root, action, binding, Some(legacy_name))? {
        OriginalState::IntentOnly => return Err(uncertain("intent exists but signed bytes are missing")),
        OriginalState::Signed(tx) | OriginalState::DispatchUnknown(tx) => {
            verify(&tx)?;
            check_view()?;
            reserve_sources()?;
            tx
        }
        OriginalState::Unsigned => {
            let legacy = bounded_packet(&root.join(legacy_name), MAX_SIGNED_BYTES).map_err(journal_error)?;
            let legacy = legacy.as_deref().map(canonical).transpose()?;
            if let Some(tx) = &legacy {
                verify(tx)?;
            } else if legacy_reserved || super::dispatch::pinned(root, prepared.unsigned_transaction().id())? {
                return Err(uncertain("reservation or dispatch lost its signed bytes"));
            }
            check_view()?;
            let guard = Guard { tag: *b"PALWINT1", action, binding, projection: legacy_name.to_owned() };
            decide_once(root, &format!("funded-action-{action}.intent"), binding.as_byte_slice())?;
            let guard = borsh::to_vec(&guard)?;
            let guard = [digest(&guard).as_slice(), &guard].concat();
            let guard_name = format!("funded-action-{action}.guard");
            retain_once(root, &guard_name, &guard).map_err(journal_error)?;
            reserve_sources()?;
            // The lease protects this root. Re-open the durable decision
            // after the potentially fallible source-lock callback.
            if bounded_packet(&root.join(&guard_name), 512).map_err(journal_error)?.as_deref() != Some(guard.as_slice())
                || !matches!(inspect(root, action, binding, Some(legacy_name))?, OriginalState::IntentOnly)
                || bounded_packet(&root.join(format!("funded-action-{action}.witness")), 64).map_err(journal_error)?.is_some()
            {
                return Err(uncertain("intent changed before signing"));
            }
            let tx = match legacy {
                Some(tx) => tx,
                None => {
                    let tx = fresh()?;
                    verify(&tx)?;
                    tx
                }
            };
            store_signature(root, action, binding, &tx)?;
            tx
        }
    };
    // Complete an interrupted projection from the already verified private
    // original. Never use a projection to replace bytes missing after Intent.
    let wire = borsh::to_vec(&tx)?;
    match bounded_packet(&root.join(legacy_name), MAX_SIGNED_BYTES).map_err(journal_error)? {
        Some(raw) if raw != wire => return Err(uncertain("conflicting payment projection")),
        Some(_) => (),
        None => retain_once(root, legacy_name, &wire).map_err(journal_error)?,
    }
    super::require_original(root, action, binding, &tx)?;
    Ok(tx)
}
