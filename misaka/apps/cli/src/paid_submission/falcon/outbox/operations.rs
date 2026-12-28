//! The local catalog is a way to find the exact operation for receipt.
//! It cannot establish network acceptance, a valid signature or a send right.
use super::*;
use serde_json::Value;
use std::collections::BTreeMap;

const PAGE: usize = 256;

pub(in crate::paid_submission::falcon) fn list_operations(ctx: &Ctx, owner: Hash64, after: Option<Hash64>) -> CliResult {
    let (params, _) = wallet::chain_params(ctx, ctx.network.parse().map_err(error)?)?;
    let home = dirs::home_dir().filter(|p| p.is_absolute()).ok_or_else(|| error("missing account journal home"))?;
    let network = params.net.to_string();
    let profile = digest(&(&network, params.consensus_params_id(), params.consensus_schedule_id()))?;
    let ledger = crate::paid_submission::grant_inventory::root()?;
    let result = page(&home, &ledger, &network, params.genesis.hash, profile, owner, after)?;
    println!("{result}");
    Ok(())
}

fn page(
    home: &Path, root: &Path, network: &str, genesis: Hash64, profile: Hash64, owner: Hash64, after: Option<Hash64>,
) -> Result<Value, CliError> {
    if [genesis, profile, owner].contains(&Hash64::default()) {
        return Err(error("invalid account inventory scope"));
    }
    let cursor = after.map(|id| id.to_string());
    let mut found = cursor.is_none();
    let mut selected = BTreeMap::new();
    // Bound retained review metadata, then read signed data one row at a time.
    inventory::scan(home, |ledger| {
        let intent = &ledger.intent;
        if intent.owner != owner || intent.genesis != genesis || intent.profile != profile {
            return Ok(());
        }
        let id = intent.slot.to_string();
        if let Some(start) = &cursor {
            found |= &id == start;
            if &id <= start {
                return Ok(());
            }
        }
        selected.insert(id, ledger);
        if selected.len() > PAGE + 1 {
            let _ = selected.pop_last();
        }
        Ok(())
    })?;
    if !found {
        return Err(error("missing account cursor for this owner and profile"));
    }
    let more = selected.len() > PAGE;
    let mut operations = Vec::with_capacity(selected.len().min(PAGE));
    for (_, ledger) in selected.into_iter().take(PAGE) {
        operations.push(local(&ledger, root)?);
    }
    let next = if more { operations.last().map(|row| &row["operation"]) } else { None };
    Ok(json!({"kind":"falcon-operations-v1", "network":network, "genesis":genesis, "owner":owner,
        "readOnly":true, "resendAuthorized":false, "newSignatures":0, "nextAfter":next, "operations":operations}))
}

fn local(ledger: &Outbox, root: &Path) -> Result<Value, CliError> {
    let _guard = ledger.writer()?;
    let r = &ledger.intent;
    let scope = digest(r)?;
    Journal::resume(&ledger.directory, scope)?;
    r.hold_ids()?;
    if read::<Intent>(&ledger.directory.join("review.json"),4096)?.as_ref() != Some(r) {
        return Err(error("account review changed during discovery"));
    }
    let exists = |file: &str| match ledger.directory.join(file).symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(error("invalid account stage")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(error(e)),
    };
    let action = match r.kind {
        Kind::Carrier(_) => "account-carrier",
        Kind::Possession => "falcon-possession",
        Kind::Call => "evm-call",
    };
    let signed = exists("signed.completed.json")? || exists("signed-copy-v1.json")?;
    let (submission, copy, proof) = if signed {
        let (raw, copy) = ledger.read_original()?;
        let binding = ledger.binding(&faster_hex::hex_string(&raw))?;
        let proof = ledger.dispatch_evidence(root,binding);
        let delivery = ledger.delivery_at(root, binding)?;
        if proof != ledger.dispatch_evidence(root,binding) {
            return Err(error("account dispatch changed during discovery"));
        }
        (delivery, copy, proof)
    } else {
        let stage = read::<Value>(&ledger.directory.join("signed.intent.json"), 64 << 10)?;
        if stage.as_ref().is_some_and(|row| row != &json!({"version":1,"binding":scope,"request":r})) {
            return Err(error("invalid account signing intent"));
        }
        let mut missing = ledger.has_consumption(root).unwrap_or(true);
        for file in ["ready.json","dispatch.json","attempt.json","ack.json","observed-delivery.json",
            "funding-ready.json","funding-claimed.json"]
        {
            missing |= exists(file)?;
        }
        let state = if missing && r.kind != Kind::Possession { "dispatch-outcome-unknown" }
            else if missing || stage.is_some() { "signature-unknown" } else { "review-only" };
        (state, false, None)
    };
    let held = r.slot_hold.map(|_| ledger.verify_slot_at(root).is_ok());
    Ok(json!({"operation":r.slot,"action":action,"originalSelected":r.selected,"originalParent":r.parent,
        "originalRoot":r.root,"originalDaa":r.daa.to_string(),"submission":submission,
        "recoveredFromLocalCopy":copy, "operationReservationVerified":held,
        "dispatchEvidence":proof,"feeReservationVerified":ledger.fee_verified(root)?,
        "receiptAvailable":signed && r.kind != Kind::Possession, "selectedAcceptance":null,"resendAuthorized":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use misaka_input_reservations::{Mode, prepare, shared};

    fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }

    fn fixture(home: &Path, id: u64, owner: Hash64) -> Outbox {
        let root = home.join(".misaka-account-v1");
        private_directory(&root).unwrap();
        let intent = Intent {
            slot_hold:Some(2), call_review:None, carrier_review:None, slot:h(id), kind:Kind::Call,
            evm_endpoint:true, committed_root:h(2), genesis:h(3), owner, terms:h(5), endpoint:h(6), profile:h(7),
            selected:h(8), parent:h(9), root:h(10), daa:9_007_199_254_740_993,
        };
        let directory = root.join(intent.slot.to_string());
        let journal = Journal::open(&directory, digest(&intent).unwrap()).unwrap();
        write_new_json(&directory.join("review.json"), &intent).unwrap();
        Outbox { directory, intent, journal, resumed:false }
    }

    fn ready(outbox: &Outbox, root: &Path) -> Hash64 {
        let (owner,key) = outbox.intent.hold_ids().unwrap();
        prepare(root, owner.as_bytes(), &[key.as_bytes()], Mode::Fresh).unwrap().commit().unwrap();
        let raw = outbox.retain_at(root, || Ok(vec![11,22,33])).unwrap();
        outbox.grant(&raw).unwrap()
    }

    #[test]
    fn offline_account_discovery_pins_owner_profile_and_cursor_and_never_returns_signed_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let book = home.join("book");
        let list = |owner, after| page(home, &book, "example", h(3), h(7), owner, after);
        assert_eq!(list(h(4),None).unwrap()["operations"], json!([]));
        assert!(!home.join(".misaka-account-v1").exists());
        let first = fixture(home, 11, h(4));
        let other = fixture(home, 12, h(5));
        let second = fixture(home, 13, h(4));
        assert!(first.retain_at(&book, || Err(error("interrupted"))).is_err());
        let scope = list(h(4),None).unwrap();
        assert_eq!(scope["operations"].as_array().unwrap().len(), 2);
        assert!(scope["operations"].as_array().unwrap().iter().any(|r|r["submission"] == "signature-unknown"));
        assert!(!book.exists());
        assert!(list(h(4),Some(other.slot())).is_err());
        assert_eq!(page(home, &book, "example", h(3), h(77), h(4), None).unwrap()["operations"], json!([]));
        let binding = ready(&second, &book);
        let packet = second.directory.join("signed.completed.json");
        std::fs::remove_file(&packet).unwrap();
        let row = local(&second, &book).unwrap();
        assert_eq!(row["originalDaa"], "9007199254740993");
        assert_eq!(row["receiptAvailable"], true);
        assert_eq!(row["recoveredFromLocalCopy"], true);
        assert_eq!(row["submission"], "signed-no-dispatch-evidence");
        assert_eq!(row["dispatchEvidence"], "prepared");
        assert!(row["feeReservationVerified"].is_null());
        assert_eq!(row["resendAuthorized"], false);
        assert!(row["selectedAcceptance"].is_null());
        assert!(row.get("hex").is_none());
        assert!(second.claim_at(&book, binding).is_err());
        assert!(!packet.exists());
        let mut ids = [first.slot().to_string(),second.slot().to_string()];
        ids.sort();
        let next = list(h(4), Some(ids[0].parse().unwrap())).unwrap();
        assert_eq!(next["operations"].as_array().unwrap().len(), 1);
        assert_eq!(next["operations"][0]["operation"], ids[1]);
    }

    #[test]
    fn sequence_only_restore_or_different_original_never_confirms_unused_dispatch() {
        let tmp = tempfile::tempdir().unwrap();
        let original = tmp.path().join("original");
        let restored = tmp.path().join("restored");
        let ledger = fixture(tmp.path(),11,h(4));
        let binding = ready(&ledger,&original);
        let (owner,key) = ledger.intent.hold_ids().unwrap();
        prepare(&restored,owner.as_bytes(),&[key.as_bytes()],Mode::Fresh).unwrap().commit().unwrap();
        let row = local(&ledger,&restored).unwrap();
        assert_eq!(row["operationReservationVerified"],true);
        assert_eq!(row["dispatchEvidence"],"missing");
        assert_eq!(row["submission"],"signed-no-dispatch-evidence");
        assert!(ledger.claim_at(&restored,binding).is_err());
        assert!(!ledger.has_consumption(&restored).unwrap());
        ledger.preparation(h(73)).unwrap().prepare(&restored,Mode::Fresh).unwrap().commit().unwrap();
        assert_eq!(local(&ledger,&restored).unwrap()["dispatchEvidence"],"unavailable");
        assert!(ledger.claim_at(&restored,binding).is_err());
        assert_eq!(local(&ledger,&original).unwrap()["dispatchEvidence"],"prepared");
        ledger.claim_at(&original,binding).unwrap();
        assert_eq!(local(&ledger,&original).unwrap()["dispatchEvidence"],"consumed");
    }

    #[test]
    fn restored_ready_directory_never_reopens_a_shared_account_delivery() {
        let tmp = tempfile::tempdir().unwrap();
        let [a,b,common] = ["a","b","common"].map(|name|tmp.path().join(name));
        let ledger = fixture(tmp.path(),11,h(4));
        let binding = ready(&ledger, &a);
        assert_eq!(ledger.delivery_at(&a, binding).unwrap(),"signed-not-dispatched");
        // Simulate loss of power immediately after the one-use claim.
        ledger.consume_at(&a,binding).unwrap();
        let book = shared::initialize(&common,2).unwrap().book;
        assert!(!shared::enroll(&a,&common,book,0, |_| Ok(vec![])).unwrap());
        assert!(shared::enroll(&b,&common,book,1, |_| Ok(vec![])).unwrap());
        for root in [&a,&b] {
            assert_eq!(ledger.delivery_at(root,binding).unwrap(),"dispatch-outcome-unknown");
            assert!(ledger.claim_at(root,binding).is_err());
            assert!(ledger.consume_at(root,h(17)).is_err());
        }
        assert!(!ledger.directory.join("dispatch.json").exists());
        assert!(ledger.directory.join("ready.json").exists());
        let sent = fixture(tmp.path(),12,h(4));
        let sent_binding = ready(&sent, &a);
        sent.claim_at(&a,sent_binding).unwrap();
        std::fs::remove_file(sent.directory.join("dispatch.json")).unwrap();
        write_new_json(&sent.directory.join("ready.json"), &sent_binding).unwrap();
        assert!(sent.claim_at(&a,sent_binding).is_err());
    }

    #[test]
    fn remembered_account_delivery_survives_local_observation_rollback() {
        let tmp = tempfile::tempdir().unwrap();
        let book = tmp.path().join("book");
        let ledger = fixture(tmp.path(),11,h(4));
        let binding = ready(&ledger,&book);
        ledger.remember_delivery_at(&book,binding).unwrap();
        ledger.remember_delivery_at(&book,binding).unwrap();
        std::fs::remove_file(ledger.directory.join("observed-delivery.json")).unwrap();
        write_new_json(&ledger.directory.join("ready.json"), &binding).unwrap();
        assert_eq!(local(&ledger,&book).unwrap()["submission"],"dispatch-outcome-unknown");
        assert!(ledger.claim_at(&book,binding).is_err());
    }
}
