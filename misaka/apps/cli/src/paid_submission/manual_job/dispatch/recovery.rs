//! Recovery has no signer, dispatch transition, input release or RPC dependency.
//! A crash after completing the journal may precede both ready.json and the
//! public packet. Never recreate ready.json, even when the packet is intact.
use super::*;
use crate::paid_submission::{persist_new, signing_journal::Journal};
use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
use serde_json::{Value, json};
use std::{io::Write, os::unix::fs::OpenOptionsExt};

pub(super) struct Original {
    pub destination: Destination,
    pub binding: Hash64,
    pub status: &'static str,
    pub bytes: Vec<u8>,
    pub tx: Transaction,
}

pub(super) fn load(output: &Path, require_output: bool) -> Result<Original, CliError> {
    let dir = directory(output);
    let scope = read::<Value>(&dir.join("scope.json"), 4096)?.ok_or_else(|| error("missing original service journal"))?;
    let binding: Hash64 = serde_json::from_value(scope["binding"].clone()).map_err(error)?;
    let journal = Journal::resume(&dir, binding)?;
    let destination =
        read::<Destination>(&dir.join("destination.json"), 8192)?.ok_or_else(|| error("missing service destination"))?;
    let bytes =
        journal.inspect::<Vec<u8>>(STEP, &binding, MAX_BYTES * 5)?.ok_or_else(|| error("missing completed service packet"))?;
    if bytes.len() > MAX_BYTES
        || destination.version != 1
        || !matches!(destination.purpose.as_str(), "review-job-v2" | "operator-enrollment-v2")
    {
        return Err(error("invalid service journal destination or size"));
    }
    let tx: Transaction = borsh::from_slice(&bytes).map_err(error)?;
    if !tx.id_is_current()
        || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.inputs.len() != 1
        || borsh::to_vec(&tx).map_err(error)? != bytes
        || require_output && crate::natural_target::read_bounded(output, MAX_BYTES)? != bytes
    {
        return Err(error("service packet differs from the completed journal"));
    }
    // Absence of every handoff file is ambiguous. A partial or contradictory
    // stage is an error, not a fallback to a new first dispatch.
    let status = if let Some((status, record)) = observed_stage(&dir)? {
        if record.destination != destination
            || record.binding != binding
            || record.attempt != 1
            || record.remaining != 0
            || record.signed_packet != digest(&(STEP, &bytes))?
        {
            return Err(error("dispatch evidence differs from the completed packet"));
        }
        status
    } else {
        "signed-no-dispatch-evidence"
    };
    Ok(Original { destination, binding, status, bytes, tx })
}

fn replace_missing(output: &Path, genesis: Hash64) -> Result<Value, CliError> {
    let dir = directory(output);
    let guard =
        std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&dir).map_err(error)?;
    guard.try_lock().map_err(|_| error("service dispatch busy"))?;
    let saved = load(output, false)?;
    if genesis != saved.destination.genesis {
        return Err(error("service packet belongs to another genesis"));
    }
    persist_new(output, |f| f.write_all(&saved.bytes).map_err(error))?;
    Ok(json!({"kind":"restored-service-packet","version":1,"transaction":saved.tx.id(),
        "purpose":saved.destination.purpose,"subject":saved.destination.subject,"originalParent":saved.destination.parent,
        "genesis":genesis,"submission":saved.status,"resendAuthorized":false,"acceptanceConfirmed":false}))
}

pub(crate) fn restore(ctx: &crate::node::Ctx, output: &Path) -> CliResult {
    let (params, _) = crate::wallet::chain_params(ctx, ctx.network.parse().map_err(error)?)?;
    let report = replace_missing(output, params.genesis.hash)?;
    println!("{report}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paid_submission::signing_journal::Step;
    use kaspa_consensus_core::tx::{TransactionInput, TransactionOutpoint};

    #[test]
    fn completion_before_handoff_recovers_only_the_packet_and_never_infers_dispatch() {
        let tmp = tempfile::tempdir().unwrap();
        let output = tmp.path().join("job");
        let dir = directory(&output);
        let h = Hash64::from_u64_word;
        let binding = h(10);
        let journal = Journal::open(&dir, binding).unwrap();
        let dest = Destination {
            version: 1,
            purpose: "review-job-v2".into(),
            subject: h(1),
            genesis: h(2),
            parameters: "p".into(),
            schedule: "s".into(),
            endpoint: h(3),
            parent: h(4),
            header_commitment: h(5),
            native_post_state: None,
            import_epoch: Some(7),
        };
        write_new_json(&dir.join("destination.json"), &dest).unwrap();
        let Step::Fresh(pending) = journal.begin::<Vec<u8>>(STEP, &binding, MAX_BYTES * 5).unwrap() else { panic!() };
        assert!(replace_missing(&output, h(2)).is_err());
        let input = TransactionInput::new(TransactionOutpoint::new(h(6), 1), vec![1], 0, 0);
        let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![1, 2, 3]);
        let bytes = borsh::to_vec(&tx).unwrap();
        pending.complete(&bytes).unwrap();
        assert!(replace_missing(&output, h(3)).is_err());
        let result = replace_missing(&output, h(2)).unwrap();
        assert_eq!(result["submission"], "signed-no-dispatch-evidence");
        assert_eq!(result["resendAuthorized"], false);
        assert!(stage(&dir).is_err());
        assert_eq!(load(&output, true).unwrap().bytes, bytes);
        assert!(replace_missing(&output, h(2)).is_err());
        std::fs::remove_file(&output).unwrap();
        let handoff = Handoff::new(&output, dest, binding, &bytes).unwrap();
        handoff.ready().unwrap();
        handoff.consume().unwrap();
        assert_eq!(replace_missing(&output, h(2)).unwrap()["submission"], "dispatch-outcome-unknown");
        assert!(handoff.consume().is_err());
        std::fs::remove_file(&output).unwrap();
        let mut mismatch = handoff.record;
        mismatch.binding = h(11);
        write_new_json(&dir.join("ack.json"), &mismatch).unwrap();
        assert!(replace_missing(&output, h(2)).is_err());
        assert!(!output.exists());
    }
}
