//! Read local account scopes under the enrollment lock. Do not recursively
//! open the book here. The shared enrollment code verifies each exact hold
//! against the local book, or the original member on an interrupted join.
use super::*;
use crate::paid_submission::grant_inventory;
use kaspa_consensus_core::tx::{Transaction, TransactionOutpoint};
use misaka_input_reservations::shared::{AccountSlot, RequiredHold};

pub(super) fn scan(home: &Path, mut visit: impl FnMut(Outbox) -> CliResult) -> CliResult {
    let root = home.join(".misaka-account-v1");
    match root.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(m) if m.is_dir() && m.permissions().mode() & 0o077 == 0 => (),
        _ => return Err(error("unprotected account journal root")),
    }
    for item in std::fs::read_dir(root).map_err(error)? {
        let directory = item.map_err(error)?.path();
        let meta = directory.symlink_metadata().map_err(error)?;
        if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
            return Err(error("unexpected file in account journal root"));
        }
        let intent = read::<Intent>(&directory.join("review.json"), 4096)?.ok_or_else(|| error("missing original account review"))?;
        if directory.file_name() != Some(std::ffi::OsStr::new(&intent.slot.to_string())) {
            return Err(error("account slot and journal directory disagree"));
        }
        let journal = Journal::resume(&directory, digest(&intent)?)?;
        visit(Outbox { directory, intent, journal, resumed:true })?;
    }
    Ok(())
}

// The only operation permitted to acquire a first slot here is a legacy
// account journal. Its native input hold must still predate enrollment.
pub(in crate::paid_submission) fn account_slots(home: &Path) -> Result<Vec<AccountSlot>, CliError> {
    let mut slots = Vec::new();
    scan(home, |ledger| {
        let (owner, key) = ledger.intent.hold_ids()?;
        slots.push(AccountSlot { owner, key, predates_inventory:ledger.intent.slot_hold.is_none() });
        Ok(())
    })?;
    Ok(slots)
}

fn fee_input(ledger: &Outbox) -> Result<Option<TransactionOutpoint>, CliError> {
    let exists = |name: &str| -> Result<bool, CliError> {
        match ledger.directory.join(name).symlink_metadata() {
            Ok(m) if m.is_file() => Ok(true),
            Ok(_) => Err(error("invalid account stage file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(error(e)),
        }
    };
    let point = ledger.intent.carrier_review.as_ref().and_then(|r| r.point);
    if exists("signed.completed.json")? || exists("signed-copy-v1.json")? {
        // Includes old reviews without a separately retained input and a
        // checked original copy after interruption of the completion write.
        let (raw, _) = ledger.read_original()?;
        let tx: Transaction = borsh::from_slice(&raw).map_err(error)?;
        if !tx.id_is_current() || tx.inputs.len() != 1 || borsh::to_vec(&tx).map_err(error)? != raw
            || point.is_some_and(|p| p != tx.inputs[0].previous_outpoint)
        {
            return Err(error("wrong account carrier input in enrollment journal"));
        }
        return Ok(Some(tx.inputs[0].previous_outpoint));
    }
    for name in ["ready.json", "dispatch.json", "attempt.json", "ack.json", "observed-delivery.json"] {
        if exists(name)? {
            return Err(error("account delivery lost its signed carrier; restore before enrollment"));
        }
    }
    let Some(stage) = read::<serde_json::Value>(&ledger.directory.join("signed.intent.json"), 64 << 10)? else {
        // No signing stage. If a fee was already reserved it is still
        // copied by the full-book mirror, never released by this reader.
        return Ok(None);
    };
    if stage != json!({"version":1, "binding":digest(&ledger.intent)?, "request":ledger.intent}) || point.is_none() {
        return Err(error("account signing intent lacks a verified original fee input; restore before enrollment"));
    }
    Ok(point)
}

impl Outbox {
    pub(super) fn fee_verified(&self, root: &Path) -> Result<Option<bool>, CliError> {
        if !matches!(self.intent.kind, Kind::Carrier(_)) {
            return Ok(None);
        }
        let Some(point) = self.intent.carrier_review.as_ref().and_then(|r| r.point) else {
            // Legacy catalogs lack the point. Receipt independently checks
            // the actual carrier input even on these older journals.
            return Ok((self.intent.slot_hold == Some(2)).then_some(false));
        };
        let hold = grant_inventory::client_hold(
            self.intent.genesis, &self.directory, "pq-account-v1", self.intent.slot, digest(&self.intent)?, [point],
        )?;
        Ok(Some(hold.verify(root).is_ok()))
    }

    // Enrollment already owns the book. Derive the required sets without
    // acquiring it recursively, never reconstruct an absent marker.
    fn required_deliveries(&self, holds: &mut Vec<RequiredHold>) -> CliResult {
        if self.intent.slot_hold != Some(2) || (self.intent.kind == Kind::Call && !self.intent.evm_endpoint) {
            return Ok(());
        }
        let completed = match self.directory.join("signed.completed.json").symlink_metadata() {
            Ok(m) if m.is_file() => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            _ => return Err(error("invalid account completion stage")),
        };
        let claimed = read::<Hash64>(&self.directory.join("funding-claimed.json"),4096)?;
        let mut delivery = false;
        for name in ["ready.json", "funding-ready.json", "dispatch.json", "observed-delivery.json", "ack.json"] {
            delivery |= read::<Hash64>(&self.directory.join(name),4096)?.is_some();
        }
        if !completed && !delivery && claimed.is_none() {
            return Ok(());
        }
        let (raw, _) = self.read_original()?;
        let binding = self.binding(&faster_hex::hex_string(&raw))?;
        holds.push(self.preparation(binding)?);
        if let Some(carrier) = claimed {
            if self.intent.kind != Kind::Possession {
                return Err(error("fee continuation on a non-possession operation"));
            }
            holds.push(self.consumption(digest(&(binding,carrier))?)?);
        } else if matches!(status(&self.directory,binding)?, "dispatch-outcome-unknown" | "rpc-acknowledged") {
            holds.push(self.consumption(binding)?);
        }
        Ok(())
    }
}

pub(in crate::paid_submission) fn account_fee_holds(home: &Path) -> Result<Vec<RequiredHold>, CliError> {
    let mut holds = Vec::new();
    scan(home, |ledger| {
        let (owner, key) = ledger.intent.hold_ids()?;
        // Recheck modern sequence ownership even when rejoining a book
        // whose member was already copied before the interruption.
        if ledger.intent.slot_hold.is_some() {
            holds.push(RequiredHold { owner, keys:vec![key] });
        }
        ledger.required_deliveries(&mut holds)?;
        if let Kind::Carrier(_) = ledger.intent.kind
            && let Some(point) = fee_input(&ledger)?
        {
            holds.push(grant_inventory::client_hold(
                ledger.intent.genesis, &ledger.directory, "pq-account-v1", ledger.intent.slot, digest(&ledger.intent)?, [point],
            )?);
        }
        Ok(())
    })?;
    Ok(holds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_spk, subnets::SUBNETWORK_ID_NATIVE, tx::TransactionInput};
    use misaka_input_reservations::{Mode, shared::{enroll_with_journals, initialize}};

    fn journal(home: &Path, point: Option<TransactionOutpoint>) -> Outbox {
        let h = Hash64::from_u64_word;
        let root = home.join(".misaka-account-v1");
        private_directory(&root).unwrap();
        let carrier_review = point.map(|point| {
            let output = kaspa_rpc_core::RpcTransactionOutput {
                value:200_000_000, script_public_key:p2pkh_mldsa87_spk(&h(2).as_bytes()), verbose_data:None,
            };
            let funding: paid_hex64::Funding = serde_json::from_value(json!({
                "point":point, "output":output, "accepting_daa":4, "payer_seed":"unused", "fee_cap":300,
            })).unwrap();
            CarrierReview::new(None, &funding).unwrap()
        });
        let expected = Authority { generation:0, key_commitment:h(11), dual_required:false, falcon:None };
        let intent = Intent {
            slot_hold:Some(if point.is_some() { 2 } else { 1 }), call_review:None, carrier_review, slot:h(1),
            kind:Kind::Carrier(expected), evm_endpoint:false,
            committed_root:h(2), genesis:h(3), owner:h(4), terms:h(5), endpoint:h(6), profile:h(7),
            selected:h(8), parent:h(9), root:h(10), daa:11,
        };
        let directory = root.join(intent.slot.to_string());
        let journal = Journal::open(&directory,digest(&intent).unwrap()).unwrap();
        write_new_json(&directory.join("review.json"), &intent).unwrap();
        Outbox { directory, intent, journal, resumed:false }
    }

    #[test]
    fn falcon_join_checks_fee_intent_before_membership_and_after_reopening_a_shared_book() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join("book");
        let other = home.join("other");
        let common = home.join("common");
        let book = initialize(&common,2).unwrap().book;
        let point = TransactionOutpoint::new(Hash64::from_u64_word(50),1);
        let ledger = journal(home, Some(point));
        assert!(ledger.retain_at(&root, || Err(error("result unknown"))).is_err());
        let holds = account_fee_holds(home).unwrap();
        assert_eq!(holds.len(),2);
        holds[0].prepare(&root,Mode::Fresh).unwrap().commit().unwrap();
        let join = || enroll_with_journals(&root,&common,book,0,&[],&[],
            |home| Ok(account_slots(home).unwrap()), |home,_| Ok(account_fee_holds(home).unwrap()));
        assert!(join().is_err());
        holds[1].prepare(&root,Mode::Fresh).unwrap().commit().unwrap();
        assert!(!join().unwrap());
        assert!(misaka_input_reservations::shared::enroll(&other,&common,book,1,|_| Ok(vec![])).unwrap());
        assert!(join().unwrap());
        for hold in &holds {
            hold.verify(&root).unwrap();
            assert!(hold.verify(&other).is_err());
            assert!(hold.prepare(&other,Mode::Fresh).is_err());
        }
        let input = misaka_input_reservations::input_key(ledger.intent.genesis,point).unwrap();
        std::fs::remove_file(common.join(input.to_string())).unwrap();
        assert!(join().is_err());
        assert!(!common.join(input.to_string()).exists());
    }

    #[test]
    fn resident_join_cannot_reuse_a_falcon_fee_and_rechecks_both_on_resume() {
        use crate::paid_submission::grant_book::shared::enrollment_holds;
        use misaka_input_reservations::shared::{
            ResidentInventory, ResidentStatus, enroll, enroll_with_consumption_checks, resident_guard, resident_hold, resident_status,
        };
        let h = Hash64::from_u64_word;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let [root, other, common, holder] = ["book", "other", "common", "holder"].map(|name| home.join(name));
        let book = initialize(&common, 2).unwrap().book;
        private_directory(&holder).unwrap();
        drop(resident_guard(&root, &holder).unwrap());
        let fee = TransactionOutpoint::new(h(50), 1);
        let separate = TransactionOutpoint::new(h(51), 1);
        let ledger = journal(&home, Some(fee));
        assert!(ledger.retain_at(&root, || Err(error("result unknown"))).is_err());
        let genesis = ledger.intent.genesis;
        let holds = enrollment_holds(&home, &[], &|_| Ok(false)).unwrap();
        assert_eq!(holds.len(), 2);
        let group = |point| resident_hold(genesis, h(52), 0, h(53), &[(point, h(54), h(55))]).unwrap();
        let join = |point| {
            enroll_with_consumption_checks(
                &root, &common, book, 0, &[], &[], |home| Ok(account_slots(home).unwrap()), enrollment_holds,
                std::slice::from_ref(&holder),
                |dirs| Ok(vec![ResidentInventory { root: dirs[0].clone(), genesis, policy: h(52), groups: vec![group(point)] }]),
            )
        };
        holds[0].prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        assert!(join(separate).is_err(), "missing fee reservation");
        holds[1].prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        assert!(join(fee).is_err(), "two owners for the same input");
        assert_eq!(resident_status(&root).unwrap(), ResidentStatus::Standalone);
        assert!(!join(separate).unwrap());
        assert!(enroll(&other, &common, book, 1, |_| Ok(vec![])).unwrap());
        assert!(join(separate).unwrap());
        assert!(join(fee).is_err());
        for hold in holds.iter().chain(std::iter::once(&group(separate))) {
            hold.verify(&root).unwrap();
            assert!(hold.prepare(&other, Mode::Fresh).is_err());
        }
    }

    #[test]
    fn dispatch_requires_the_original_fee_and_enrollment_rechecks_both_delivery_markers() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join("book");
        let point = TransactionOutpoint::new(Hash64::from_u64_word(20),7);
        let ledger = journal(home,Some(point));
        let slot = account_fee_holds(home).unwrap().pop().unwrap();
        slot.prepare(&root,Mode::Fresh).unwrap().commit().unwrap();
        let tx = Transaction::new(0,vec![TransactionInput::new(point,vec![1],0,1)],vec![],0,SUBNETWORK_ID_NATIVE,0,vec![]);
        let fee = grant_inventory::client_hold(
            ledger.intent.genesis,&ledger.directory,"pq-account-v1",ledger.intent.slot,digest(&ledger.intent).unwrap(),[point],
        ).unwrap();
        fee.prepare(&root,Mode::Fresh).unwrap().commit().unwrap();
        let bytes = ledger.retain_at(&root, || Ok(borsh::to_vec(&tx).unwrap())).unwrap();
        let binding = ledger.grant(&bytes).unwrap();
        let pending = account_fee_holds(home).unwrap();
        assert_eq!(pending.len(),3);
        let incomplete = home.join("restored");
        for hold in &pending[..2] { hold.prepare(&incomplete,Mode::Fresh).unwrap().commit().unwrap(); }
        assert_eq!(ledger.fee_verified(&incomplete).unwrap(),Some(false));
        assert!(ledger.claim_at(&incomplete,binding).is_err());
        assert!(!ledger.has_consumption(&incomplete).unwrap());
        assert_eq!(ledger.fee_verified(&root).unwrap(),Some(true));
        ledger.claim_at(&root,binding).unwrap();
        let dispatched = account_fee_holds(home).unwrap();
        assert_eq!(dispatched.len(),4);
        for hold in &dispatched { hold.verify(&root).unwrap(); }
        let key = ledger.preparation(binding).unwrap().keys[0];
        std::fs::remove_file(root.join(key.to_string())).unwrap();
        assert!(dispatched[1].verify(&root).is_err());
        assert_eq!(ledger.dispatch_evidence(&root,binding),Some("consumed"));
        assert!(ledger.claim_at(&root,binding).is_err());
    }

    #[test]
    fn identical_external_carrier_retires_local_grant_only_on_explicit_remember() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join("book");
        let point = TransactionOutpoint::new(Hash64::from_u64_word(63),5);
        let ledger = journal(home,Some(point));
        let slot = account_fee_holds(home).unwrap().pop().unwrap();
        slot.prepare(&root,Mode::Fresh).unwrap().commit().unwrap();
        let tx = Transaction::new(0,vec![TransactionInput::new(point,vec![1],0,1)],vec![],0,SUBNETWORK_ID_NATIVE,0,vec![]);
        let fee = grant_inventory::client_hold(
            ledger.intent.genesis,&ledger.directory,"pq-account-v1",ledger.intent.slot,digest(&ledger.intent).unwrap(),[point],
        ).unwrap();
        fee.prepare(&root,Mode::Fresh).unwrap().commit().unwrap();
        let bytes = ledger.retain_at(&root, || Ok(borsh::to_vec(&tx).unwrap())).unwrap();
        let binding = ledger.grant(&bytes).unwrap();
        let original = || json!({"kind":ledger.intent.kind, "submission":"signed-not-dispatched"});
        assert!(original()["kind"].get("carrier").is_some());
        let mut changed = tx.clone();
        changed.inputs[0].signature_script[0] ^= 1;
        assert_eq!(tx.id(),changed.id());
        assert!(ledger.observe_carrier_at(&root,binding,&changed,&mut original(),true,false,true).is_err());
        let mut report = original();
        ledger.observe_carrier_at(&root,binding,&tx,&mut report,true,false,false).unwrap();
        assert_eq!(report["localSubmission"],"signed-not-dispatched");
        assert_eq!(report["submission"],"dispatch-outcome-unknown");
        assert_eq!(report["deliveryObserved"],true);
        assert!(!ledger.has_consumption(&root).unwrap());
        let mut withdrawn = original();
        ledger.observe_carrier_at(&root,binding,&tx,&mut withdrawn,false,true,true).unwrap();
        assert_eq!(withdrawn["deliveryObserved"],false);
        assert_eq!(withdrawn["dispatchEvidence"],"consumed");
        assert!(ledger.claim_at(&root,binding).is_err());
        assert!(!ledger.directory.join("dispatch.json").exists());
        assert!(!ledger.directory.join("ack.json").exists());
    }

    #[test]
    fn old_carrier_requires_saved_bytes_when_the_fee_point_was_not_recorded() {
        let temp = tempfile::tempdir().unwrap();
        let ledger = journal(temp.path(),None);
        let point = TransactionOutpoint::new(Hash64::from_u64_word(70),3);
        let tx = Transaction::new(0,vec![TransactionInput::new(point,vec![1],0,1)], vec![],0,SUBNETWORK_ID_NATIVE,0,vec![]);
        ledger.retain_at(&temp.path().join("book"), || Ok(borsh::to_vec(&tx).unwrap())).unwrap();
        assert_eq!(fee_input(&ledger).unwrap(),Some(point));
        std::fs::remove_file(ledger.directory.join("signed.completed.json")).unwrap();
        assert_eq!(fee_input(&ledger).unwrap(),Some(point));
        std::fs::remove_file(ledger.directory.join("signed-copy-v1.json")).unwrap();
        assert!(account_fee_holds(temp.path()).is_err());
    }
}
