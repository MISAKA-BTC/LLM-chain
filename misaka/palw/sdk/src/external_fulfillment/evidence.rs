//! Offline inspection of the operator's retained delivery journal. A recorded
//! provider receipt is historical evidence. Only reconcile_delivery() may
//! attest that the publication and provider still agree.
use super::{Entry, Handoff, Phase, Prefix, Request};
use borsh::BorshDeserialize;
use kaspa_consensus_core::Hash64;
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{self, ErrorKind},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

fn invalid() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "delivery evidence does not match the requested reservation")
}

pub(super) fn read<T: BorshDeserialize>(path: &Path) -> io::Result<Option<T>> {
    let mut file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 4096 || meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(invalid());
    }
    borsh::from_reader(&mut file).map(Some)
}

pub fn recorded_delivery(dir: &Path, genesis: Hash64, policy: Hash64, source: Hash64, request: Hash64) -> io::Result<Value> {
    Ok(inspect(dir, genesis, policy, source, Some(request))?.0)
}

/// Recover the request ID from the original protected source only. This
/// does not query the provider, issue a delivery or assert a current result.
pub fn recorded_delivery_by_source(dir: &Path, genesis: Hash64, policy: Hash64, source: Hash64) -> io::Result<Value> {
    Ok(inspect(dir, genesis, policy, source, None)?.0)
}

pub(super) fn inspect(
    dir: &Path, genesis: Hash64, policy: Hash64, source: Hash64, expected: Option<Hash64>,
) -> io::Result<(Value, Option<Request>, bool)> {
    if [genesis, policy, source].contains(&Hash64::default()) || expected == Some(Hash64::default()) {
        return Err(invalid());
    }
    let owner = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(dir)?;
    let meta = owner.metadata()?;
    if meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(invalid());
    }
    // SAFETY: the open directory pins the same lock used by run_journal_with.
    if unsafe { libc::flock(owner.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    super::same_directory(&owner, dir)?;
    let stop = read::<Hash64>(&dir.join("safety-stop-v1"))?;
    let namespace = read::<(Hash64, Hash64, Hash64)>(&dir.join("namespace-v1"))?;
    let frontier = read::<Prefix>(&dir.join("protected-v1"))?;
    if namespace.is_some_and(|(_, g, p)| g != genesis || p != policy) {
        return Err(io::Error::new(ErrorKind::InvalidInput, "external delivery journal belongs to a different genesis or policy"));
    }
    if stop == Some(Hash64::default())
        || namespace.is_some_and(|(network, _, _)| network == Hash64::default())
        || frontier.is_some_and(|p| namespace.is_none() || [p.block,p.root].contains(&Hash64::default()))
    {
        return Err(invalid());
    }
    let saved = read::<Handoff>(&dir.join(format!("handoff-v1-{source}")))?;
    let entry = read::<Entry>(&dir.join(format!("source-{source}")))?;
    if saved.is_some() && entry.is_none() {
        return Err(invalid());
    }
    let request = expected.or_else(|| entry.as_ref().map(|r| r.key))
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "restore the original delivery reservation to recover its request"))?;
    // A stop is journal-wide, including when another request triggered
    // it. Never report a later frontier as this request's original point.
    let mut doc = json!({"kind":"recorded-external-delivery-v1","readOnly":true,"resendAuthorized":false,
        "genesis":genesis,"policy":policy,"source":source,"request":request,"safetyStop":stop.is_some(),
        "status":if stop.is_some(){"safety-stop"}else{"unobserved"},"recordedReceipt":null,"currentFulfillment":null,
        "journalEvidence":{"stopRequest":stop,"originalAcceptance":null,"handoff":null,"frontier":frontier.map(|p|json!({"block":p.block,"root":p.root})),
            "resumeCondition":if stop.is_some(){"reconcile-safety-stop"}else{"restore-original-reservation"}}});
    super::same_directory(&owner, dir)?;
    let Some(entry) = entry else { return Ok((doc, None, stop.is_some())) };
    let req = entry.request;
    let protected = frontier.ok_or_else(invalid)?;
    if req.id().map_err(|_| invalid())? != entry.key
        || entry.key == Hash64::default()
        || req.source != source
        || req.genesis != genesis
        || req.policy != policy
        || namespace != Some((req.network, genesis, policy))
        || [protected.block, protected.root, entry.protected_at.block, entry.protected_at.root].contains(&Hash64::default())
        || (protected.block == entry.protected_at.block && protected.root != entry.protected_at.root)
        || entry.receipt.is_some_and(|r| r.request != entry.key || r.external_reference == Hash64::default())
    {
        return Err(invalid());
    }
    if request != entry.key {
        return Err(io::Error::new(ErrorKind::InvalidInput, "source belongs to another external delivery request"));
    }
    let mut receipt = entry.receipt;
    if let Some(h) = saved {
        if !h.matches(&entry) {
            return Err(invalid());
        }
        let [funding, intent] = h.accepted;
        doc["journalEvidence"]["originalAcceptance"] = json!({
            "source":{"block":funding.block,"transaction":funding.transaction},
            "intent":{"block":intent.block,"transaction":intent.transaction},
        });
        doc["journalEvidence"]["handoff"] = json!(match h.phase {
            Phase::Ready => "before-provider",
            Phase::Attempted => "provider-outcome-unknown",
            Phase::Received(r) => { receipt = Some(r); "receipt-recorded" }
        });
    }
    doc["reservation"] = json!({"network":req.network,"owner":req.owner,"destination":req.destination,"asset":req.asset,
        "amount":req.amount.to_string(),"nonce":req.nonce.to_string(),"protectedBlock":entry.protected_at.block,"protectedRoot":entry.protected_at.root});
    doc["recordedReceipt"] = json!(receipt.map(|r| json!({"request":r.request,"externalReference":r.external_reference})));
    if stop.is_none() {
        doc["journalEvidence"]["resumeCondition"] = json!(if receipt.is_some() {
            "recheck-recorded-receipt"
        } else {
            "lookup-original-request"
        });
        doc["status"] = json!(if receipt.is_some() { "receipt-recorded" } else { "awaiting-provider-lookup" });
    }
    Ok((doc, Some(req), stop.is_some()))
}
