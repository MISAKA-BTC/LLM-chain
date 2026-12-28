//! Local lifetime capacity only. A hold has no assignment, payer binding,
//! continuation index, pending spend, or signed change output.
use super::*;

#[derive(Default)]
pub(super) struct Usage {
    pub(super) actions: usize,
    pub(super) fees: u64,
    pub(super) input: u64,
    pub(super) bytes: u64,
}

impl Policy {
    fn outstanding(&self) -> impl Iterator<Item = &Reservation> {
        self.journal.key_holds.values().map(|(_, q)| q).chain(self.journal.job_holds.values()).filter(|q| !self.has_reservation(q.action))
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn remember_job_cost(&mut self, cost:&Reservation) -> io::Result<()> {
        let [point] = cost.sources.as_slice() else {return Err(invalid("Job hold needs one carrier source"))};
        if self.journal.key_holds.contains_key(&cost.action)
            || self.journal.job_holds.get(&cost.action).is_some_and(|prior|!super::super::job_resources::same_cost(prior,cost))
            || self.reservations.get(&cost.action).is_some_and(|prior|!super::super::job_resources::same_cost(prior,cost))
            || self.reserved_sources.get(point).is_some_and(|a| *a != cost.action) {
            return Err(invalid("Job resource hold disagrees with payer history"));
        }
        if !self.has_reservation(cost.action) {
            self.check_budget(std::iter::once(cost))?;
        }
        self.journal.job_holds.insert(cost.action,cost.clone());
        Ok(())
    }

    // Saturation is conservative for selector hints. Admission uses checked
    // sums over the exact rows in check_budget.
    pub(super) fn usage(&self, except: Option<Hash64>) -> Usage {
        let mut used =
            Usage { actions: self.reservations.len(), fees: self.reserved_fees, input: self.reserved_input, bytes: self.signed_bytes };
        for q in self.outstanding().filter(|q| Some(q.action) != except) {
            used.actions = used.actions.saturating_add(1);
            used.fees = used.fees.saturating_add(q.fee_sompi);
            used.input = used.input.saturating_add(q.input_sompi);
            used.bytes = used.bytes.saturating_add(q.signed_bytes);
        }
        used
    }

    // Capacity at today's quote, after all signed debits and unresolved
    // KEY/Job holds. This does not assume another spendable input exists.
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn job_quote_count(&self, cost: &Reservation) -> Option<u64> {
        if self.has_reservation(cost.action) || self.journal.job_holds.contains_key(&cost.action)
            || self.journal.key_holds.contains_key(&cost.action) { return None; }
        let used = self.usage(None);
        Some([
            u64::from(self.terms.maximum_actions).checked_sub(u64::try_from(used.actions).ok()?)?,
            self.terms.maximum_total_fees_sompi.checked_sub(used.fees)?.checked_div(cost.fee_sompi)?,
            self.terms.maximum_reserved_input_sompi.checked_sub(used.input)?.checked_div(cost.input_sompi)?,
            self.terms.maximum_signed_bytes.checked_sub(used.bytes)?.checked_div(cost.signed_bytes)?,
        ].into_iter().min()?)
    }

    pub(super) fn check_budget<'a>(&self, fresh: impl Iterator<Item = &'a Reservation>) -> io::Result<()> {
        let mut count = self.reservations.len();
        let mut fees = self.reserved_fees;
        let mut input = self.reserved_input;
        let mut bytes = self.signed_bytes;
        let exhausted = || invalid("FundingAuthorityExhausted: autonomous policy finite budget is exhausted");
        let mut charge = |record: &Reservation| -> io::Result<()> {
            count = count.checked_add(1).filter(|n| *n <= self.terms.maximum_actions as usize).ok_or_else(exhausted)?;
            fees = fees.checked_add(record.fee_sompi).filter(|n| *n <= self.terms.maximum_total_fees_sompi).ok_or_else(exhausted)?;
            input = input
                .checked_add(record.input_sompi)
                .filter(|n| *n <= self.terms.maximum_reserved_input_sompi)
                .ok_or_else(exhausted)?;
            bytes = bytes.checked_add(record.signed_bytes).filter(|n| *n <= self.terms.maximum_signed_bytes).ok_or_else(exhausted)?;
            Ok(())
        };
        for q in self.outstanding() {
            charge(q)?;
        }
        for record in fresh {
            if let Some(held) = self.journal.job_holds.get(&record.action) {
                if self.has_reservation(record.action) || !super::super::job_resources::same_cost(held,record) {
                    return Err(invalid("Job carrier changes its reserved input or cost"));
                }
            } else if let Some((_, q)) = self.journal.key_holds.get(&record.action) {
                // The real KEY has its own view and binding but must cost
                // exactly what was included above. Do not add it twice.
                if self.has_reservation(record.action)
                    || record.sources != q.sources
                    || record.source_class != q.source_class
                    || record.fee_sompi != q.fee_sompi
                    || record.input_sompi != q.input_sompi
                    || record.signed_bytes != q.signed_bytes
                {
                    return Err(invalid("successor payment differs from its enrollment budget"));
                }
            } else {
                charge(record)?;
            }
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn has_enrollment_budget(&self, key: Hash64) -> bool {
        self.journal.key_holds.contains_key(&key)
    }

    // Do not let an interrupted or replaced JOIN journal reach the owner's
    // duty signature. Recheck again under the ordinary payer publication lease.
    pub(in crate::palw_tb1_holder) fn check_key_quote(&self, root: &Path, quote: &Reservation) -> io::Result<()> {
        self.check_unsigned_cost(quote)?;
        if self.has_enrollment_budget(quote.action) {
            let _lease = self.journal.acquire(root)?;
            self.journal.check(root, self.id, std::slice::from_ref(quote))?;
            if root.join(format!("autonomous-reservation-{}-{}", self.id, self.reservations.len())).try_exists()? {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        Ok(())
    }

    pub(super) fn check_hold(&self, join: &Reservation, key: &Reservation) -> io::Result<()> {
        if self.journal.key_pool.enrollments.get(&join.action) != Some(&key.action)
            || !self.journal.key_pool.is_key_action(key.action)
            || self.journal.key_holds.contains_key(&key.action)
            || !group::ordinary(std::slice::from_ref(join))
            || join.binding == digest(&[])
            || key.binding != digest(&[])
            || join.selected_tip != key.selected_tip
            || join.import_epoch != key.import_epoch
            || join.admitted_daa != key.admitted_daa
        {
            return Err(invalid("invalid enrollment and elected KEY budget pairing"));
        }
        self.check_enrollment_pair(join, key)
    }

    pub(super) fn check_real_payment(&self, record: &Reservation) -> io::Result<()> {
        if self.journal.job_holds.contains_key(&record.action) && record.binding == digest(&[]) {
            return Err(invalid("an unsigned Job quote cannot become a payment"));
        }
        if self.journal.key_pool.is_key_action(record.action) && record.binding == digest(&[]) {
            return Err(invalid("an unsigned KEY quote cannot become a payment"));
        }
        Ok(())
    }

    pub(in crate::palw_tb1_holder) fn reserve_enrollment(
        &mut self,
        root: &Path,
        config: &Config,
        join: Reservation,
        key: Option<Reservation>,
    ) -> io::Result<()> {
        if !self.journal.key_pool.enrollments.contains_key(&join.action) {
            return Err(invalid("missing enrollment payer authority"));
        }
        self.reserve_one(root, config, join, key)
    }
}

// A lookahead must not advance income discovery or install a future
// continuation grant. Only explicitly delegated, unspent roots are probed.
impl Policy {
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn direct_job_roots(
        &self, action: Hash64,
    ) -> io::Result<impl Iterator<Item = TransactionOutpoint> + '_> {
        if self.has_continuation() || self.has_reservation(action)
            || self.journal.job_holds.contains_key(&action)
            || self.journal.key_holds.contains_key(&action)
            || self.journal.key_pool.is_key_action(action)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(self.terms.authorized_sources.iter().copied())
    }

    // A candidate that fits together with today's quote can still overrun
    // the lifetime limit after the previous projections. Price the entire
    // prefix against one publication and the outstanding KEY and Job holds.
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn direct_job_prefix_fits(
        &self, current: &Reservation, prior: &[Reservation], next: &Reservation,
    ) -> bool {
        let mut actions = HashSet::new();
        let mut points = HashSet::new();
        let rows = std::iter::once(current).chain(prior).chain(std::iter::once(next));
        for (index, row) in rows.clone().enumerate() {
            let [point] = row.sources.as_slice() else { return false };
            if (index != 0 && (row.source_class != SourceClass::SpendableNative || !self.terms.authorized_sources.contains(point)))
                || row.selected_tip != current.selected_tip
                || row.import_epoch != current.import_epoch
                || row.admitted_daa != current.admitted_daa
                || !actions.insert(row.action)
                || !points.insert(*point)
                || self.check_new(row).is_err()
            {
                return false;
            }
        }
        if self.outstanding().any(|held| actions.contains(&held.action) || held.sources.iter().any(|p| points.contains(p))) {
            return false;
        }
        self.check_budget(rows).is_ok()
    }
}
