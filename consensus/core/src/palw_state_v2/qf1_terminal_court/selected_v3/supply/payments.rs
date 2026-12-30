//! G14 material payment rows belong to the accepting block. A restored
//! receipt alone cannot justify borrowing a debit from an earlier edge.
use super::*;

// A fee can cover multiple coordinates. Each accepted request must still
// create its own owner, original position and pending case. An answer
// must close that same case, changing only pending. The selected child
// alone cannot show whether a different parent commitment was replaced.
pub(super) fn check_coordinate(
    route: &Route,
    entries: &[Entry],
    mirror: usize,
    claim: Hash64,
    actor: Hash64,
    prior: Option<Duty>,
    duty: Duty,
) -> io::Result<()> {
    let answering = match (prior, duty.reply) {
        (None, None) => false,
        (Some(old), Some(_)) if old.reply.is_none() => true,
        (Some(old), None) if old.reply.is_none() => return Ok(()), // inconclusive at lock, no new native service
        _ => return Err(invalid()),
    };
    let scoped = |tag: &[u8]| [tag, claim.as_byte_slice(), actor.as_byte_slice()].concat();
    let keys = [
        scoped(REQUEST_SUPPLIER),
        scoped(REQUEST_AT),
        public_key(OPENING_REPLY, actor),
        material_key(claim, actor),
        scoped(REQUEST_TURN),
        opening_part_key(claim, actor),
    ];
    let mut seen = [false; 6];
    for (i, entry) in entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        let Some(n) = keys.iter().position(|k| k == key) else { continue };
        if i >= mirror || std::mem::replace(&mut seen[n], true) || route.aux.get(&(TABLE, key.clone())) != new.as_ref() {
            return Err(invalid());
        }
        // The retained request creates an empty slot. Only a paid
        // reply consuming that exact slot can close the supplier case.
        if n == 5 {
            let (absent, reserved) = if answering { (new, old) } else { (old, new) };
            if absent.is_some() || !reserved.as_ref().is_some_and(Vec::is_empty) {
                return Err(invalid());
            }
            continue;
        }
        let raw = new.as_deref().ok_or_else(invalid)?;
        if n == 3 {
            let mut case: PanelMaterialCase = borsh::from_slice(raw)?;
            if case.pending == answering || case.request != duty.request.block || case.deadline != duty.deadline {
                return Err(invalid());
            }
            if answering {
                case.pending = true;
                if old.as_ref() != Some(&borsh::to_vec(&case)?) {
                    return Err(invalid());
                }
                continue;
            }
        }
        if old.is_some() {
            return Err(invalid());
        }
    }
    // derive() binds the child values to the registered lot, the exact
    // response block and the accepted material bytes.
    let scheduled = !answering && route.aux.contains_key(&(TABLE, keys[4].clone()));
    if seen != [!answering, !answering, answering, true, scheduled, true]
        || route.aux.contains_key(&(TABLE, scoped(crate::palw_state_v2::qf1_terminal_court::REQUEST_RETRY)))
    {
        return Err(invalid());
    }
    Ok(())
}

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
