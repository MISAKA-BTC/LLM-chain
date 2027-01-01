//! Follow the whole selected panel payout row through unrelated credits
//! and key reuse. Only the docket's own ordered additions contribute to
//! its totals. The physical row changes exactly once per native write.
use super::*;
use crate::palw_state_v2::PalwPayoutV2;

impl CourtPaymentAuditV3 {
    pub(super) fn selected_credits(
        &mut self,
        claim: Hash64,
        before: &Accounts,
        after: &Accounts,
        clock: u64,
        rows: &[Entry],
    ) -> io::Result<()> {
        let mut rows = rows.iter();
        self.attribute(claim, before, after, clock, |to, amount, remaining| {
            let row = rows.next().ok_or_else(invalid)?;
            let (_, next) = queue::addition(row, palw_panel_payout_key_v1(&to), to, amount)?;
            if next.amount > remaining {
                return Err(invalid());
            }
            // Attribute in writer order. The adjacent payout rows will
            // then undo these exact amounts in reverse order.
            Ok(remaining)
        })?;
        if rows.len() != 0 {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn rewind_addition(&mut self, key: Hash64, old: Option<PalwPayoutV2>, new: PalwPayoutV2) -> io::Result<()> {
        let Some((to, segment)) = self.recipients.get_mut(&key) else { return Ok(()) };
        queue::check_increase(key, old, new)?;
        if new.payload != *to || segment.drained == Some(self.edge) || segment.remaining != new.amount {
            return Err(invalid());
        }
        segment.remaining = old.map_or(0, |p| p.amount);
        Ok(())
    }

    pub(super) fn rewind_drain(&mut self, key: Hash64, old: PalwPayoutV2, output: crate::api::CourtDrainV3) -> io::Result<()> {
        let Some((to, segment)) = self.recipients.get_mut(&key) else { return Ok(()) };
        // A drain leaves the key absent before any new same-edge
        // credits. Never overwrite unexplained funds with a later drain.
        if old.payload != *to || segment.remaining != 0 || segment.drained == Some(self.edge) || old.amount == 0 {
            return Err(invalid());
        }
        *segment = Segment { remaining: old.amount, drained: Some(self.edge), output: Some(output) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn point(n: u64) -> Point {
        Point { block: h(n), daa_score: n, blue_score: n, subsidy: 0 }
    }

    fn row(payee: Hash64, old: u64, new: u64) -> Entry {
        let payout = |amount| (amount != 0).then_some(PalwPayoutV2 { payload: payee, amount });
        Entry::Payout { key: palw_panel_payout_key_v1(&payee), old: payout(old), new: payout(new) }
    }

    #[test]
    fn an_unrelated_addition_cannot_replace_a_missing_first_credit_or_the_old_drain() {
        let to = h(5);
        let claim = h(30);
        let new = Accounts::from([(
            h(6),
            ServiceBalance {
                opening: 30,
                held: 15,
                occupation_burn: 10,
                delivery: vec![(terminal_position(h(3), 3), to, 5)],
                ..Default::default()
            },
        )]);
        let seed = || {
            let mut a = CourtPaymentAuditV3::default();
            a.register(claim, &new, |_| Ok(12)).unwrap();
            a
        };
        let mut a = seed();
        a.rewind(&point(4), &[row(to, 5, 12)], None).unwrap();
        assert_eq!(a.recipients[&palw_panel_payout_key_v1(&to)].1.remaining, 5);
        let actual = [row(to, 0, 5)];
        a.selected_credits(claim, &Accounts::new(), &new, 3, &actual).unwrap();
        a.rewind(&point(3), &actual, None).unwrap();
        assert_eq!(a.recipients[&palw_panel_payout_key_v1(&to)].1.remaining, 0);
        assert_eq!(a.finish_claim(claim).unwrap(), (1, 0, 5));
        assert!(seed().selected_credits(claim, &Accounts::new(), &new, 3, &[]).is_err());
        assert!(seed().selected_credits(claim, &Accounts::new(), &new, 3, &[row(to, 5, 12)]).is_err());
        assert!(seed().rewind(&point(4), &[row(to, 5, 11)], None).is_err());
        assert!(seed().rewind(&point(4), &[row(to, 7, 0)], Some((h(12), Some(1)))).is_err());
    }

    #[test]
    fn a_changed_payload_cannot_hide_an_addition_or_drain_of_the_original_service_key() {
        let payee = h(8);
        let key = palw_panel_payout_key_v1(&payee);
        let claim = h(12);
        let account = ServiceBalance {
            opening: 20,
            occupation_burn: 5,
            delivery: vec![(terminal_position(h(3), 3), payee, 10)],
            refund: Some((payee, 0)),
            storage: BTreeMap::from([(payee, 5)]),
            ..Default::default()
        };
        let balances = Accounts::from([(h(7), account)]);
        let audit = |pending| {
            let mut a = CourtPaymentAuditV3::default();
            a.register(claim, &balances, |_| Ok(pending)).unwrap();
            a
        };
        let other = PalwPayoutV2 { payload: h(9), amount: 10 };
        let write = Entry::Payout { key, old: None, new: Some(other) };
        assert!(audit(10).rewind(&point(4), &[write], None).is_err());
        let drain = Entry::Payout { key, old: Some(other), new: None };
        let coinbase = Some((h(90), Some(1)));
        assert!(audit(0).rewind(&point(4), &[drain], coinbase).is_err());
        let mut valid = audit(0);
        assert!(valid.tracks_drain(key, payee));
        assert!(valid.tracks_drain(key, other.payload));
        assert!(!valid.tracks_drain(h(99), payee));
        // A different queue can pay the same address independently.
        let unrelated = Entry::Payout { key: h(99), old: None, new: Some(PalwPayoutV2 { payload: payee, amount: 1 }) };
        valid.rewind(&point(4), &[row(payee, 10, 0), unrelated], coinbase).unwrap();
        let delivery = [row(payee, 0, 10)];
        valid.selected_credits(claim, &Accounts::new(), &balances, 3, &delivery).unwrap();
        valid.rewind(&point(3), &delivery, None).unwrap();
        assert_eq!(valid.finish_claim(claim).unwrap(), (1, 10, 0));
    }

    #[test]
    fn same_block_reuse_detaches_the_refund_before_attributing_a_merged_delivery_output() {
        let claim = h(9);
        let to = h(15);
        let source = h(90);
        let live = ServiceBalance {
            opening: 30,
            occupation_burn: 10,
            held: 15,
            delivery: vec![(terminal_position(h(1), 1), to, 5)],
            ..Default::default()
        };
        let mut released = live.clone();
        released.held = 0;
        released.storage.insert(to, 5);
        released.refund = Some((to, 10));
        let first = Accounts::from([(source, live)]);
        let closed = Accounts::from([(source, released)]);
        let mut a = CourtPaymentAuditV3::default();
        a.register(claim, &closed, |_| Ok(10)).unwrap();
        let refund = row(to, 0, 10);
        a.selected_credits(claim, &first, &closed, 3, std::slice::from_ref(&refund)).unwrap();
        a.rewind(&point(3), &[row(to, 12, 0), refund], Some((h(71), Some(4)))).unwrap();
        assert_eq!(a.recipients[&palw_panel_payout_key_v1(&to)].1.output.unwrap().index, Some(3));
        a.rewind(&point(2), &[row(to, 5, 12)], None).unwrap();
        let paid = [row(to, 0, 5)];
        a.selected_credits(claim, &Accounts::new(), &first, 1, &paid).unwrap();
        a.rewind(&point(1), &paid, None).unwrap();
        // The 7 unrelated units and provider hold count in neither total.
        assert_eq!(a.finish_claim(claim).unwrap(), (1, 5, 10));
    }
}
