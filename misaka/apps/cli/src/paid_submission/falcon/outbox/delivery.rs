//! Sequence ownership survives an outbox restore but is not proof that the
//! signed bytes have never been sent. Reserve each one-use boundary in the
//! same shared book, outside the restorable directory.
use super::*;
use misaka_input_reservations::{Mode, shared::{RequiredHold, occupied_read_only}};

impl Outbox {
    fn consumption(&self, binding: Hash64) -> Result<RequiredHold, CliError> {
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

    pub(super) fn check_funding_consumption(&self, binding: Hash64, carrier: Hash64) -> CliResult {
        let root = crate::paid_submission::grant_inventory::root()?;
        // Earlier completed registrations may only have the local link.
        self.consumed_at(&root, digest(&(binding, carrier))?)?;
        Ok(())
    }

    pub(super) fn delivery_at(&self, root: &Path, binding: Hash64) -> Result<&'static str, CliError> {
        let local = status(&self.directory, binding)?;
        if self.intent.kind == Kind::Possession {
            return Ok(local);
        }
        // Inspection is still available when the original home is missing.
        // A different member or a torn marker cannot establish "unsent".
        match self.consumed_at(root, binding) {
            Ok(false) if local != "signed-not-dispatched" || self.verify_slot_at(root).is_ok() => Ok(local),
            Ok(true) if local == "rpc-acknowledged" => Ok(local),
            _ => Ok("dispatch-outcome-unknown"),
        }
    }

    pub(super) fn claim_at(&self, root: &Path, binding: Hash64) -> CliResult {
        if self.intent.kind == Kind::Possession || self.delivery_at(root, binding)? != "signed-not-dispatched" {
            return Err(error("account dispatch already consumed or unavailable; reconcile the original receipt"));
        }
        self.require_completed(binding)?;
        self.consume_at(root, binding)?;
        // If either file write fails, the permanent shared claim still
        // excludes a retry, including from a restored ready directory.
        claim(&self.directory, binding)
    }

    // A matching EVM observation retires a ready grant, including when the
    // selected transaction later disappears. Never rebuild a missing slot
    // during a receipt check or create a claim on a different member.
    pub(super) fn retain_consumption(&self, root: &Path, binding: Hash64) -> CliResult {
        if self.verify_slot_at(root).is_ok() && !self.consumed_at(root, binding)? {
            self.consume_at(root, binding)?;
        }
        Ok(())
    }
}
