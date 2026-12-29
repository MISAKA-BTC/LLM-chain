//! Derived from retained originals, never a wire tag or spending authority.
//! A later release cannot rename an already earned delivery. A different
//! execution of the same signed filing cannot reuse its old credits.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceIds {
    pub deposit: Hash64,
    pub terminal: Option<Hash64>,
}

// Stream long price and part schedules instead of materializing a copy
// of a signed Start or a terminal receipt while rewinding a large book.
fn digest(domain: &[u8], value: &impl BorshSerialize) -> io::Result<Hash64> {
    struct Writer(Sha3_512);
    impl io::Write for Writer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.update(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut w = Writer(Sha3_512::new().chain_update(domain));
    value.serialize(&mut w)?;
    Ok(Hash64::from_bytes(w.0.finalize().into()))
}

impl ServiceIds {
    pub(super) fn derive(scope: Scope, e: &Entry, release: Option<&Release>) -> io::Result<Self> {
        let first = e.parts.first().ok_or_else(invalid)?;
        let deposit = digest(b"GC2CRT03/deposit/v1", &(scope, &e.start, e.origin, e.ordinary_source, first.fee_recipient))?;
        let terminal = release.map(|r| digest(b"GC2CRT03/release/v1", &(deposit, e.stored, e.supply_fault, r))).transpose()?;
        Ok(Self { deposit, terminal })
    }

    pub(super) fn credit_id(&self, c: ServiceCredit, at: Position) -> io::Result<Hash64> {
        let (base, role, index) = match c.purpose {
            ServicePurpose::Delivery(i) => (self.deposit, 0u8, i),
            ServicePurpose::Judgment => (self.terminal.ok_or_else(invalid)?, 1, 0),
            ServicePurpose::Refund => (self.terminal.ok_or_else(invalid)?, 2, 0),
        };
        digest(b"GC2CRT03/credit/v1", &(base, role, index, at, c.source, c.recipient, c.amount))
    }
}

/// The only amounts eligible for a reserve ID are the original,
/// positive holds. The map is borrowed from the checked release.
pub struct ServiceRecords<'a> {
    ids: ServiceIds,
    amounts: Option<&'a BTreeMap<Hash64, u64>>,
}

impl ServiceRecords<'_> {
    pub fn ids(&self) -> ServiceIds {
        self.ids
    }

    pub fn storage_id(&self, recipient: Hash64, amount: u64) -> io::Result<Hash64> {
        if amount == 0 || self.amounts.and_then(|m| m.get(&recipient)) != Some(&amount) {
            return Err(invalid());
        }
        digest(b"GC2CRT03/storage/v1", &(self.ids.terminal.ok_or_else(invalid)?, recipient, amount))
    }
}

impl Book {
    /// An original ID can be reopened from either side of an unchanged
    /// journal. Only the selected reader can attest to its membership.
    pub fn service_ids(&self, id: Case) -> io::Result<ServiceIds> {
        Ok(self.service_records(id)?.ids())
    }

    pub fn service_records(&self, id: Case) -> io::Result<ServiceRecords<'_>> {
        let e = self.entries.get(&id).ok_or_else(invalid)?;
        let release = if self.releases.contains_key(&id) {
            Some(self.checked_release(id)?)
        } else {
            self.check_unreleased(id)?;
            None
        };
        Ok(ServiceRecords { ids: ServiceIds::derive(self.scope, e, release)?, amounts: release.map(|r| &r.fees.storage) })
    }
}
