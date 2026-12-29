//! Ordered, non-spendable view of the positive credits admitted by the
//! dedicated account. A storage reservation is not an accepted delivery.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ServicePurpose {
    Delivery(u32),
    Judgment,
    Refund,
}

impl ServicePurpose {
    pub fn column(self) -> usize {
        match self {
            Self::Delivery(_) => 0,
            Self::Judgment => 1,
            Self::Refund => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceCredit {
    pub source: Hash64,
    pub purpose: ServicePurpose,
    pub block: Hash64,
    pub recipient: Hash64,
    pub amount: u64,
}

impl Book {
    /// Same stable order as the open-first projection, then part order,
    /// judgment and the one payer refund. Never truncate before validation.
    pub fn visit_service_credits(&self, mut visit: impl FnMut(ServiceCredit) -> io::Result<()>) -> io::Result<()> {
        let mut closed = 0;
        for (&id, entry) in self.filings_open_first() {
            let release = if self.releases.contains_key(&id) {
                closed += 1;
                Some(self.checked_release(id)?)
            } else {
                self.check_unreleased(id)?;
                None
            };
            let source = entry.start.source;
            if !self.spent.contains(&source) || source == Hash64::default() || entry.parts.is_empty() {
                return Err(invalid());
            }
            let mut emit = |purpose, block, recipient, amount| {
                if amount == 0 || block == Hash64::default() || recipient == Hash64::default() {
                    return Err(invalid());
                }
                visit(ServiceCredit { source, purpose, block, recipient, amount })
            };
            for (i, part) in entry.parts.iter().enumerate() {
                let amount = *entry.start.quote.delivery.get(i).ok_or_else(invalid)?;
                if part.index as usize != i || part.generation != entry.start.generation {
                    return Err(invalid());
                }
                emit(ServicePurpose::Delivery(part.index), part.accepted.block, part.fee_recipient, amount)?;
            }
            if let Some(r) = release {
                if r.fees.adjudication != 0 {
                    emit(ServicePurpose::Judgment, r.accepted.block, r.adjudicator.ok_or_else(invalid)?, r.fees.adjudication)?;
                }
                if r.fees.refund != 0 {
                    emit(ServicePurpose::Refund, r.accepted.block, r.refund, r.fees.refund)?;
                }
            }
        }
        if closed != self.releases.len() || self.entries.len() != self.spent.len() {
            return Err(invalid());
        }
        Ok(())
    }
}
