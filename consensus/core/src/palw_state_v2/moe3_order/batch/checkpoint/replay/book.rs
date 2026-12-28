//! Both edges use the original forward journal. Keep only one outstanding
//! release and the running totals of its auction. Refunds and reservation
//! index writes can intervene, and the replacement can itself close later
//! in the same block, so the final OPEN map alone is insufficient.
use super::*;

struct Cancellation {
    target: Hash64,
    row: Pending,
    tx: Option<Hash64>,
    replaced: bool,
}

#[derive(Default)]
pub(super) struct Releases {
    cancel: Option<Cancellation>,
    fill: Option<(Hash64, Outcome, Receipt)>,
    clearing: Option<(Hash64, u64, u64)>,
}

impl Releases {
    pub(super) fn open(
        &mut self,
        child: &PalwChainStateV2,
        point: PalwBlockContextV2,
        order: Hash64,
        old: Option<&[u8]>,
        new: Option<&[u8]>,
    ) -> Checked<()> {
        if let Some((id, outcome, receipt)) = self.fill.take() {
            if id != order || new.is_some() {
                return Err(INVALID);
            }
            let (_, _, profile): Clock = child.kernel_route.as_ref().ok_or(INVALID)?.aux_row(TABLE, CLOCK).ok_or(INVALID)?;
            let row: Pending = record(old)?;
            check_release(row, outcome, receipt, profile, point.daa_score)?;
            let (_, buys, sells) = self.clearing.as_mut().ok_or(INVALID)?;
            let lots = if row.0.3 { buys } else { sells };
            *lots = lots.checked_add(outcome.1.1).ok_or(INVALID)?;
            return Ok(());
        }
        if self.clearing.is_some() {
            return Err(INVALID);
        }
        if let Some(c) = &mut self.cancel {
            // Replace is a single signed action. Only the price, size,
            // fee cap and deadlines may change, never the reservation owner.
            let next: Pending = record(new)?;
            if old.is_some() || c.tx != Some(order) || c.replaced || c.row.0.2 == venue::CONTINUOUS
                || c.row.0 != next.0 || c.row.2.1 != next.2.1 || c.row.2.0 < point.daa_score
            {
                return Err(INVALID);
            }
            c.replaced = true;
            return Ok(());
        }
        let Some(raw) = old else {
            record::<Pending>(new)?;
            return Ok(());
        };
        let row: Pending = record(Some(raw))?;
        if row.0.2 == venue::CONTINUOUS {
            venue::check_replayed_expiry(child, point, order, row, new.is_none())?;
        }
        if new.is_some() {
            // A resting maker may be partially filled more than once.
            let next: Pending = record(new)?;
            let mut expected = row;
            expected.1.1 = next.1.1;
            if row.0.2 != venue::CONTINUOUS || next != expected || next.1.1 == 0 || next.1.1 >= row.1.1 {
                return Err(INVALID);
            }
        } else if row.0.2 != venue::CONTINUOUS
            || child.kernel_route.as_ref().ok_or(INVALID)?.aux.contains_key(&(TABLE, index(CANCEL, order)))
        {
            // Full maker fills and expiry have a terminal CLOB history row
            // instead of a cancellation. venue::replay checks that history.
            self.cancel = Some(Cancellation { target: order, row, tx: None, replaced: false });
        }
        Ok(())
    }

    pub(super) fn cancel(&mut self, target: Hash64, tx: Hash64) -> Checked<()> {
        let c = self.cancel.as_mut().ok_or(INVALID)?;
        if c.target != target || c.tx.is_some() {
            return Err(INVALID);
        }
        c.tx = Some(tx);
        Ok(())
    }

    pub(super) fn nonce(&mut self, account: &[u8]) -> Checked<()> {
        if self.clearing.is_some() {
            return Err(INVALID);
        }
        if let Some(c) = self.cancel.take() {
            let (model, owner, _, _) = c.row.0;
            if c.tx.is_none() || account.strip_prefix(model.as_byte_slice().as_slice()) != Some(owner.as_byte_slice().as_slice()) {
                return Err(INVALID);
            }
        }
        Ok(())
    }

    pub(super) fn fill(&mut self, id: Hash64, outcome: Outcome, receipt: Receipt) -> Checked<()> {
        let (digest, _, _) = self.clearing.get_or_insert((outcome.0.0, 0, 0));
        if self.cancel.is_some() || self.fill.is_some() || *digest != outcome.0.0 || receipt.0.2 == venue::CONTINUOUS {
            return Err(INVALID);
        }
        self.fill = Some((id, outcome, receipt));
        Ok(())
    }

    pub(super) fn close(&mut self, id: Hash64, receipt: Receipt) -> Checked<()> {
        if self.cancel.is_some() || self.fill.is_some() {
            return Err(INVALID);
        }
        if receipt.0.2 == venue::CONTINUOUS {
            return self.finish();
        }
        let (digest, buys, sells) = self.clearing.take().ok_or(INVALID)?;
        let (price, matched, pool, _, _) = receipt.1;
        if id != digest || matched != buys.min(sells) || pool != buys.abs_diff(sells) || (price == 0) != (buys == 0 && sells == 0) {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(super) fn finish(&self) -> Checked<()> {
        if self.cancel.is_some() || self.clearing.is_some() {
            return Err(INVALID);
        }
        Ok(())
    }
}

fn check_release(row: Pending, outcome: Outcome, receipt: Receipt, profile: Profile, daa: u64) -> Checked<()> {
    let ((_, owner, buy), (lots, filled, cash, atoms)) = outcome;
    let ((_, model, period, _), (price, _, _, _, _), _) = receipt;
    let signed = if profile.listing.is_some() { venue::ROUND_BASE.checked_add(period).ok_or(INVALID)? } else { period };
    if row.0 != (model, owner, signed, buy) || lots != row.1.1 || filled > lots {
        return Err(INVALID);
    }
    let rate = if row.2.1 { Creator::LegacyRegistered } else { Creator::Genesis };
    let held = limit(row).checked(profile.rules(), rate).map_err(|_| INVALID)?;
    let unit = rate.fees(100).net;
    let tick = price.checked_div(unit).ok_or(INVALID)?;
    let limit_tick = u64::from(row.1.0);
    let outside = if buy { tick > limit_tick } else { tick < limit_tick };
    if price % unit != 0 || tick > u64::from(profile.max_tick)
        || (filled != 0 && (tick == 0 || row.2.0 < daa || outside))
    {
        return Err(INVALID);
    }
    let paid = if buy { filled.checked_mul(100).and_then(|n| n.checked_mul(tick)).ok_or(INVALID)? } else { 0 };
    let delivered = if buy { 0 } else { u128::from(filled).checked_mul(profile.lot_atoms).ok_or(INVALID)? };
    if cash.checked_add(paid) != Some(held.sompi) || atoms.checked_add(delivered) != Some(held.atoms) {
        return Err(INVALID);
    }
    Ok(())
}
