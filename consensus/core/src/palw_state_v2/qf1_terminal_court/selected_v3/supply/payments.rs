//! G14 material payment rows belong to the accepting block. A restored
//! receipt alone cannot justify borrowing a debit from an earlier edge.
use super::*;

pub(super) struct NativeFees {
    claim: Hash64,
    response: bool,
    last: usize,
    fees: Charges,
}

impl NativeFees {
    fn read(entries: &[Entry], block: Hash64, claim: Hash64, response: bool) -> io::Result<Self> {
        let main = public_key(MATERIAL_PAYMENT, block);
        let reference = public_key(REFERENCE_PAYMENT, block);
        let mut paid = [None, None];
        let mut last = 0;
        for (i, entry) in entries.iter().enumerate() {
            let Entry::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
            let index = if key == &main {
                0
            } else if key == &reference {
                1
            } else {
                continue;
            };
            if old.is_some() || paid[index].is_some() {
                return Err(invalid());
            }
            paid[index] = Some(debit(borsh::from_slice(new.as_deref().ok_or_else(invalid)?)?)?);
            last = i;
        }
        Ok(Self { claim, response, last, fees: (paid[0].ok_or_else(invalid)?, paid[1]) })
    }

    // Only a single material payload can be charged in a block. A
    // request can cover several coordinates of the same Original.
    pub(super) fn bind(
        cache: &mut Option<Self>,
        entries: &[Entry],
        i: usize,
        now: Observed,
        claim: Hash64,
        prior: Option<Duty>,
        duty: Duty,
    ) -> io::Result<()> {
        let (response, at, fees) = match (prior, duty.reply) {
            (None, None) => (false, duty.request, duty.paid),
            (Some(old), Some((at, fees))) if old.reply.is_none() => (true, at, fees),
            (Some(old), None) if old.reply.is_none() => return Ok(()), // lock, no new debit
            _ => return Err(invalid()),
        };
        if at != now {
            return Err(invalid());
        }
        if let Some(old) = cache.as_ref() {
            if old.response || response || old.claim != claim {
                return Err(invalid());
            }
        } else {
            *cache = Some(Self::read(entries, now.block, claim, response)?);
        }
        let recorded = cache.as_ref().ok_or_else(invalid)?;
        if recorded.last >= i || recorded.fees != fees {
            return Err(invalid());
        }
        Ok(())
    }
}
