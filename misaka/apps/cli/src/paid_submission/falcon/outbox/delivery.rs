//! Sequence ownership survives an outbox restore but is not proof that the
//! signed bytes have never been sent. Reserve each one-use boundary in the
//! same shared book, outside the restorable directory.
use super::*;
use misaka_input_reservations::{Mode, shared::{RequiredHold, occupied_read_only}};

impl Outbox {
    // A sequence hold predates the signature, so it cannot establish
    // which bytes were prepared for this one-use transition.
    pub(super) fn preparation(&self, binding: Hash64) -> Result<RequiredHold, CliError> {
        let (_, slot) = self.intent.hold_ids()?;
        let key = digest(&("pq-account-preparation-v1", slot))?;
        let owner = digest(&("pq-account-prepared-original-v1", key, digest(&self.intent)?, binding))?;
        Ok(RequiredHold { owner, keys:vec![key] })
    }

    pub(super) fn prepare_original(&self, root: &Path, binding: Hash64) -> CliResult {
        self.verify_slot_at(root)?;
        if self.resumed || self.intent.slot_hold != Some(2) || self.has_consumption(root)? {
            return Err(error("cannot establish a new account preparation for this operation"));
        }
        self.preparation(binding)?.prepare(root, Mode::Fresh).and_then(|p| p.commit()).map_err(error)
    }

    pub(super) fn consumption(&self, binding: Hash64) -> Result<RequiredHold, CliError> {
        let (_, slot) = self.intent.hold_ids()?;
        // The operation, not the bytes, selects the exclusive key. A different
        // signature or endpoint can never acquire a second delivery.
        let key = digest(&("pq-account-consumption-v1", slot))?;
        let owner = digest(&("pq-account-original-v1", key, digest(&self.intent)?, binding))?;
        Ok(RequiredHold { owner, keys:vec![key] })
    }

    pub(super) fn has_consumption(&self, root: &Path) -> Result<bool, CliError> {
        let hold = self.consumption(Hash64::default())?;
        occupied_read_only(root, &hold.keys[0].as_bytes()).map_err(error)
    }

    fn consumed_at(&self, root: &Path, binding: Hash64) -> Result<bool, CliError> {
        let hold = self.consumption(binding)?;
        if !occupied_read_only(root, &hold.keys[0].as_bytes()).map_err(error)? {
            return Ok(false);
        }
        hold.verify(root).map_err(error)?;
        Ok(true)
    }

    pub(super) fn consume_at(&self, root: &Path, binding: Hash64) -> CliResult {
        self.verify_slot_at(root)?;
        self.consumption(binding)?.prepare(root, Mode::Fresh).and_then(|p| p.commit()).map_err(error)
    }

    fn evidence_at(&self, root: &Path, binding: Hash64) -> Result<&'static str, CliError> {
        if self.has_consumption(root)? {
            let claim = if self.intent.kind == Kind::Possession {
                let carrier = read::<Hash64>(&self.directory.join("funding-claimed.json"), 4096)?
                    .ok_or_else(|| error("restore the consumed Falcon fee link"))?;
                digest(&(binding, carrier))?
            } else {
                binding
            };
            if !self.consumed_at(root, claim)? {
                return Err(error("account delivery changed during inspection"));
            }
            return Ok("consumed");
        }
        let hold = self.preparation(binding)?;
        if !occupied_read_only(root, &hold.keys[0].as_bytes()).map_err(error)? {
            return Ok("missing");
        }
        if self.intent.slot_hold != Some(2) {
            return Err(error("legacy account review conflicts with a newer delivery"));
        }
        hold.verify(root).map_err(error)?;
        Ok("prepared")
    }

    pub(super) fn dispatch_evidence(&self, root: &Path, binding: Hash64) -> Option<&'static str> {
        if self.intent.kind == Kind::Call && !self.intent.evm_endpoint {
            return None;
        }
        Some(self.evidence_at(root,binding).unwrap_or("unavailable"))
    }

    pub(super) fn check_funding_consumption(&self, binding: Hash64, carrier: Hash64) -> CliResult {
        let root = crate::paid_submission::grant_inventory::root()?;
        // Earlier completed registrations may only have the local link.
        let used = self.consumed_at(&root, digest(&(binding, carrier))?)?;
        if self.intent.slot_hold == Some(2) {
            self.verify_slot_at(&root)?;
            if !used {
                return Err(error("registration has lost the original shared fee claim"));
            }
            self.preparation(binding)?.verify(&root).map_err(error)?;
        }
        Ok(())
    }

    pub(super) fn delivery_at(&self, root: &Path, binding: Hash64) -> Result<&'static str, CliError> {
        let local = status(&self.directory, binding)?;
        if self.intent.kind == Kind::Possession {
            return Ok(local);
        }
        // Inspection is still available when the original home is missing.
        // A different member or a torn marker cannot establish "unsent".
        match (local, self.dispatch_evidence(root,binding)) {
            (_, Some("unavailable")) => Ok("dispatch-outcome-unknown"),
            ("rpc-acknowledged", Some("consumed")) => Ok(local),
            ("rpc-acknowledged", Some("missing")) if self.intent.slot_hold != Some(2) => Ok(local),
            ("rpc-acknowledged" | "dispatch-outcome-unknown", _) | (_, Some("consumed")) => Ok("dispatch-outcome-unknown"),
            ("signed-not-dispatched", Some("prepared")) if self.verify_slot_at(root).is_ok()
                && self.require_completed(binding).is_ok() && self.fee_verified(root)? != Some(false) => Ok(local),
            _ => Ok("signed-no-dispatch-evidence"),
        }
    }

    pub(super) fn claim_at(&self, root: &Path, binding: Hash64) -> CliResult {
        if self.intent.kind == Kind::Possession || self.delivery_at(root, binding)? != "signed-not-dispatched" {
            return Err(error("account dispatch already consumed or unavailable; reconcile the original receipt"));
        }
        self.require_completed(binding)?;
        self.consume_at(root, binding)?;
        self.preparation(binding)?.verify(root).map_err(error)?;
        if !self.consumed_at(root,binding)? || self.fee_verified(root)? == Some(false) {
            return Err(error("account reservations changed after dispatch claim; inspect the original receipt"));
        }
        // If either file write fails, the permanent shared claim still
        // excludes a retry, including from a restored ready directory.
        claim(&self.directory, binding)
    }

    // A matching carrier or EVM observation retires a ready grant, including when the
    // selected transaction later disappears. Never rebuild a missing slot
    // during a receipt check or create a claim on a different member.
    pub(super) fn retain_consumption(&self, root: &Path, binding: Hash64) -> CliResult {
        if self.verify_slot_at(root).is_ok() && !self.consumed_at(root, binding)? {
            self.consume_at(root, binding)?;
        }
        Ok(())
    }
}
