//! A protected transfer and the live recipient output have different lifetimes.
//! Preserve the original accepting position even if output zero was spent before
//! the first observation. Never use this file as a substitute for a fresh cut.
use super::*;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Protected {
    version: u8,
    id: Hash64,
    row: LockRow,
    prefix: Prefix,
}

impl Journal {
    pub(super) fn receipt_path(&self) -> io::Result<PathBuf> {
        Ok(self.dir.join(format!("payment-v1-{}", self.row().plan.request.id()?)))
    }

    fn remembered(&self) -> io::Result<Option<Protected>> {
        match self.read_receipt() {
            Err(e) if e.kind() == InvalidData => self.stop(),
            result => result,
        }
    }

    pub(super) fn inspect_receipt(&self) -> io::Result<()> {
        self.read_receipt().map(|_| ())
    }

    fn read_receipt(&self) -> io::Result<Option<Protected>> {
        let path = self.receipt_path()?;
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !meta.is_file() || meta.len() > 4096 {
            return Err(InvalidData.into());
        }
        let Ok(Some((record, checksum))) = super::super::read::<(Protected, Hash64)>(&path) else {
            return Err(InvalidData.into());
        };
        if record.version != 1
            || record.id != self.row().plan.request.id()?
            || record.prefix.block == Hash64::default()
            || record.prefix.root == Hash64::default()
            || checksum != seal(&borsh::to_vec(&record)?)
            || self.verify_payment(record.row).is_err()
            || self.row().received.is_some_and(|(_, row)| row != record.row)
        {
            return Err(InvalidData.into());
        }
        Ok(Some(record))
    }

    /// An additional ancestry check if the process died between receipt and
    /// book persistence, or a later common prefix was observed at settlement.
    pub fn receipt_check(&self, tip: Hash64) -> io::Result<Option<Query>> {
        let Some(record) = self.remembered()? else { return Ok(None) };
        let mut q = self.query(tip);
        if q.previous == Some(record.prefix) || self.settlement_check(tip).is_some_and(|v| v.previous == Some(record.prefix)) {
            return Ok(None);
        }
        q.previous = Some(record.prefix);
        Ok(Some(q))
    }

    pub(super) fn check_receipt(&self, s: &Snapshot) -> io::Result<()> {
        if let Some(old) = self.remembered()? {
            if !s.payment_protected
                || s.row != Some(old.row)
                || (s.prefix.block == old.prefix.block && s.prefix.root != old.prefix.root)
            {
                return self.stop();
            }
        }
        Ok(())
    }

    pub(super) fn retain_payment(&self, s: &Snapshot, row: LockRow) -> io::Result<()> {
        if !s.payment_protected
            || !s.lock_protected
            || s.row != Some(row)
            || s.prefix.root == Hash64::default()
            || s.prefix.block == Hash64::default()
            || self.verify_payment(row).is_err()
        {
            return self.stop();
        }
        if let Some(old) = self.remembered()? {
            if old.row != row || (old.prefix.block == s.prefix.block && old.prefix != s.prefix) {
                return self.stop();
            }
            return Ok(());
        }
        let record = Protected { version: 1, id: row.request.id()?, row, prefix: s.prefix };
        // The book's exclusive directory lock is held. Preserve the existing
        // wire format and never manufacture a live-recipient timestamp.
        save(&self.guard, &self.receipt_path()?, &(record, seal(&borsh::to_vec(&record)?)))
    }

    /// Only call after four-reader reconciliation and verification of both
    /// exact dispatches. This is a native P2 payment, not provider delivery.
    pub(super) fn receipt_view(&self, row: LockRow, prefix: Prefix) -> io::Result<Value> {
        kaspa_rpc_core::market_payout::protected_receipt(row, prefix)
    }

    /// Export public identifiers and acceptance coordinates only. A cached
    /// journal report, ACK or live recipient UTXO alone is never sufficient.
    pub fn payment_checkpoint(&self, params: &Params, readings: &[Response; 4]) -> io::Result<Option<String>> {
        if self.dir.join("safety-stop").try_exists()? || configured_policy(params) != Some(self.book.policy) {
            return Err(InvalidData.into());
        }
        let Some(s) = self.agreement(readings)? else { return Ok(None) };
        if !s.payment_protected {
            return Ok(None);
        }
        let row = s.row.ok_or(InvalidData)?;
        if self.verify_payment(row).is_err() {
            return self.stop();
        }
        kaspa_rpc_core::market_payout::ProtectedPayment::export(params, self.book.policy, self.row().plan.funding, row, s.prefix)
            .map(Some)
    }

    pub(super) fn prior_receipt(&self) -> io::Result<Option<Value>> {
        self.remembered()?.map(|r| self.receipt_view(r.row, r.prefix)).transpose()
    }

    /// Reconcile without keys. Only a protected, matching payment can advance
    /// the receipt book. A legacy row can be filled from a new verified cut.
    pub fn remember_payment(&mut self, readings: &[Response; 4], now: u64) -> io::Result<Value> {
        let report = self.inspection(readings)?;
        if !report["protectedPaymentReceipt"].is_null() {
            let Response::Observed(s) = &readings[0] else { return self.stop() };
            let r = self.row();
            if [
                Some(r.first_ms),
                self.latest_settlement().map(|v| v.0),
                r.received.map(|v| v.0),
                r.pay.as_ref().and_then(|a| a.sent_ms),
            ]
            .into_iter()
            .flatten()
            .any(|t| now < t)
            {
                return Err(InvalidInput.into());
            }
            self.record_payment(s, s.row.ok_or(InvalidData)?, now)?;
        }
        Ok(report)
    }
}
