//! Pending custody assignments on the selected branch. The payer's
//! First signature and a provider's publication signature cover different
//! statements. Neither certifies that a particular part was stored.
use super::*;
mod parts;

/// Borrow the original terms and the exact accepted prefix without
/// cloning part bodies. A caller may retrieve the corresponding physical
/// inputs with the existing Carrier reader. Reacquire by reserve_id after
/// a restart. Never carry these references into a different selection.
pub struct StorageOriginals<'a> {
    pub scope: Scope,
    pub deposit_id: Hash64,
    pub balance: upload::DepositAtCut,
    pub release_id: Hash64,
    pub reserve_id: Hash64,
    pub amount: u64,
    /// The generation currently occupying the slot. A strictly lower
    /// entry generation keeps its own source and signed allocation.
    pub latest_generation: u64,
    pub provider: settlement::Provider,
    /// The same index in both canonical authorization lists.
    pub provider_index: usize,
    /// The initial G14 supply statement and this provider's own signature.
    /// For a G14 filing these alias the filing publication. The economic
    /// statement never starts a new lease or establishes performance.
    pub supply_start: &'a Carrier,
    pub start_announcement: &'a Announcement,
    pub start_approval: &'a Approval,
    pub publication: &'a Carrier,
    pub announcement: &'a Announcement,
    pub approval: &'a Approval,
    pub first: &'a Carrier,
    pub filing_approvals: &'a [Approval],
    pub entry: &'a upload::Entry,
    pub release: &'a upload::Release,
}

type SignedSupply<'a> = (&'a Carrier, &'a Announcement, &'a [Approval]);

// Rejoin the actual signed statements once per publication. Native
// admission already verified each signature. Neither a provider's place
// in a later list nor a payment to that address can replace the initial
// signature, including for a share rounded down to zero.
fn check_publication(
    book: &upload::Book,
    (carrier, a, signatures): SignedSupply<'_>,
    initial: Option<SignedSupply<'_>>,
) -> io::Result<()> {
    let lease = &a.lease;
    if carrier.profile != book.scope.profile
        || carrier.locked.is_some()
        || lease.manifest != book.scope.manifest
        || lease.until_ms != book.times.limits.lease_until_ms
        || lease.retained_until_ms != book.times.limits.retained_until_ms
        || a.claim != book.times.claim
        || a.original != book.times.original
        || lease.providers.iter().copied().ne(signatures.iter().map(|s| s.actor))
    {
        return Err(invalid());
    }
    let origin = book.times.g14.ok_or_else(invalid)?.origin;
    match a.economic {
        None if initial.is_none() && carrier.at == origin => {
            // Both publications could agree on an alternative table.
            // Reopen the signed registration once, before any First earns fees.
            if book.times.lease != book.scope.suppliers || lease.commitment()? != book.scope.suppliers {
                return Err(invalid());
            }
            Ok(())
        }
        Some((certificate, start)) => {
            let (first, statement, _) = initial.ok_or_else(invalid)?;
            if start != first.at
                || start != origin
                || first.tx == carrier.tx
                || !carrier.at.follows(start)
                || carrier.at == start
                || carrier.at != book.times.economic.ok_or_else(invalid)?.origin
                || certificate != book.times.certified.ok_or_else(invalid)?.0
                || statement.g14 != a.g14
                || statement.lease != a.lease
            {
                return Err(invalid());
            }
            Ok(())
        }
        _ => Err(invalid()),
    }
}

impl<'a> StorageOriginals<'a> {
    /// Locate the signed G14 start and filing publication in that order.
    /// The accepting position selects the contributor and transaction.
    /// A G14-only filing has one original, repeated in both roles.
    pub fn publication_origins(&self) -> [(Position, Hash64, Hash64); 2] {
        [self.supply_start, self.publication].map(|c| (c.at, c.source_block, c.tx))
    }

    /// Derive the source's single refund independently of the provider
    /// page. Even if the payer is also a provider, only the unused amounts
    /// enter this credit. A zero refund has no payout or credit ID.
    pub fn refund_terms(&self) -> io::Result<(settlement::ReleaseCosts, Option<Hash64>)> {
        let entry = self.entry;
        let release = self.release;
        let costs = entry.start.quote.release_costs(entry.parts.len(), release.measured_units, entry.stored)?;
        let unused = [costs.unused_delivery, costs.unused_judgment, costs.unused_storage]
            .into_iter()
            .try_fold(0u64, u64::checked_add)
            .ok_or_else(invalid)?;
        if !release.failed.is_empty()
            || release.refund != entry.start.refund
            || release.source != entry.start.source
            || release.fees.refund != unused
            || release.fees.adjudication != costs.judgment
            || self.balance.held != costs.storage
        {
            return Err(invalid());
        }
        let id = if unused == 0 {
            None
        } else {
            let credit = upload::ServiceCredit {
                source: release.source,
                purpose: upload::ServicePurpose::Refund,
                block: release.accepted.block,
                recipient: release.refund,
                amount: unused,
            };
            let ids = upload::ServiceIds { deposit: self.deposit_id, terminal: Some(self.release_id) };
            Some(ids.credit_id(credit, release.accepted)?)
        };
        Ok((costs, id))
    }

    /// The selected journal reader has authenticated all publications,
    /// signatures, canonical parts and deposits. Walk First records in
    /// acceptance order, pairing the actual G14 or economic announcement
    /// with its own approvals. Never infer a provider from a fee recipient.
    pub(crate) fn visit(
        book: &'a upload::Book,
        records: &'a [Carrier],
        resume_inventory: Option<Hash64>,
        visit: impl FnMut(Self) -> io::Result<()>,
    ) -> io::Result<Hash64> {
        let inventory = book.service_inventory_id(None)?;
        if resume_inventory.is_some_and(|id| id != inventory) {
            return Err(invalid());
        }
        Self::visit_assignments(book, records, None, visit)?;
        Ok(inventory)
    }

    // A single selected reverse walk already pins its book and records.
    // Only paginated readers need the full body inventory as a cursor.
    pub(crate) fn visit_assignments(
        book: &'a upload::Book,
        records: &'a [Carrier],
        at: Option<Position>,
        mut visit: impl FnMut(Self) -> io::Result<()>,
    ) -> io::Result<()> {
        let announcements = book.checked_deliveries(records)?;
        // The writer needs only the releases on this exact edge. Older
        // releases keep their independent allocation, even at a tied clock.
        let expected = match at {
            Some(at) => book.releases.values().filter(|r| r.accepted == at).count(),
            None => book.releases.len(),
        };
        if at.is_some() && expected == 0 {
            return Ok(());
        }
        let mut closed = 0usize;
        for first in records {
            let Record::First(s, filing_approvals, _) = &first.record else { continue };
            let Some(release) = book.releases.get(&s.case) else { continue };
            if at.is_some_and(|cut| release.accepted != cut) {
                continue;
            }
            let entry = book.entries.get(&s.case).ok_or_else(invalid)?;
            let (supply_start, start_announcement, start_signatures) = announcements[0].ok_or_else(invalid)?;
            let (publication, announcement, signatures) = announcements[usize::from(s.economic)].ok_or_else(invalid)?;
            let opening = s.quote.total()?;
            let latest_generation = book.latest_generation(s.case)?;
            if !release.failed.is_empty() {
                return Err(invalid());
            }
            let balance = upload::DepositAtCut::current(opening, entry, Some(release))?;
            balance.check_successor(balance)?;
            let service = book.service_records(s.case)?;
            let ids = service.ids();
            for (provider_index, ((&provider, start_approval), approval)) in
                s.quote.providers.iter().zip(start_signatures).zip(signatures).enumerate()
            {
                let amount = *release.fees.storage.get(&provider.recipient).ok_or_else(invalid)?;
                if amount == 0 {
                    continue;
                }
                visit(Self {
                    scope: book.scope,
                    deposit_id: ids.deposit,
                    balance,
                    release_id: ids.terminal.ok_or_else(invalid)?,
                    reserve_id: service.storage_id(provider.recipient, amount)?,
                    amount,
                    latest_generation,
                    provider,
                    provider_index,
                    supply_start,
                    start_announcement,
                    start_approval,
                    publication,
                    announcement,
                    approval,
                    first,
                    filing_approvals,
                    entry,
                    release,
                })?;
            }
            closed = closed.checked_add(1).ok_or_else(invalid)?;
        }
        if closed != expected {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the join after the signature boundary. These markers are
    // never input to native admission, signature validation or payment.
    #[test]
    fn storage_reopen_requires_the_original_publication_and_held_first_after_release() {
        let h = Hash64::from_u64_word;
        let (mut book, last) = upload::test_filing_prefix();
        let id = last.case;
        let e = &book.entries[&id];
        let s = &e.start;
        let mut announcement = Announcement {
            claim: book.times.claim,
            original: book.times.original,
            g14: h(45),
            lease: Lease {
                manifest: book.times.manifest,
                until_ms: book.times.limits.lease_until_ms,
                retained_until_ms: book.times.limits.retained_until_ms,
                currency: h(26),
                burn: h(29),
                providers: vec![h(31)],
                quotes: vec![(s.bytes, s.quote.clone())],
            },
            economic: None,
        };
        let signed = hash(TAG, &announcement.lease).unwrap();
        assert_eq!(announcement.lease.commitment().unwrap(), signed);
        book.scope.suppliers = signed;
        book.times.lease = signed;
        let approvals = [s.claimant, s.payer].map(|actor| Approval { actor, signature: vec![8] });
        let first = Carrier {
            profile: book.scope.profile,
            source_daa: 1,
            source_block: h(67),
            at: e.origin,
            tx: h(68),
            actor: s.payer,
            ordinary: e.ordinary_source,
            receiver: e.parts[0].fee_recipient,
            locked: Some((s.source, s.quote.total().unwrap())),
            record: Record::First(s.clone(), approvals.to_vec(), e.parts[0].data.clone()),
            authenticated_input: None,
        };
        let publish = |a, at, n| Carrier {
            at,
            tx: h(n),
            locked: None,
            record: Record::Publish(a, vec![Approval { actor: h(31), signature: vec![n as u8] }]),
            ..first.clone()
        };
        let g14 = publish(announcement.clone(), book.times.g14.unwrap().origin, 70);
        announcement.economic = Some((h(24), g14.at));
        let economic = publish(announcement, book.times.economic.unwrap().origin, 71);
        let mut records = [g14, economic, first];
        let prior = StorageOriginals::visit(&book, &records, None, |_| panic!("unreleased deposit")).unwrap();
        let at = Position { block: h(98), ms: last.accepted.ms + 1, group: u32::MAX, order: u32::MAX };
        book.sweep(at, &[(id, BTreeSet::new())].into()).unwrap();
        let restored: upload::Book = borsh::from_slice(&borsh::to_vec(&book).unwrap()).unwrap();
        let mut refund = None;
        restored
            .visit_identified_credits(|_, id, credit| {
                if credit.purpose == upload::ServicePurpose::Refund {
                    assert!(refund.replace(id).is_none());
                }
                Ok(())
            })
            .unwrap();
        assert!(refund.is_some());
        let mut held = Vec::new();
        assert!(StorageOriginals::visit(&restored, &records, Some(prior), |_| panic!("stale inventory")).is_err());
        let inventory = book.service_inventory_id(None).unwrap();
        StorageOriginals::visit(&restored, &records, Some(inventory), |item| {
            assert_eq!(item.supply_start.tx, h(70));
            assert_eq!(item.start_approval.signature, vec![70]);
            assert_eq!(item.start_approval.actor, item.provider.recipient);
            assert_eq!(item.start_announcement.economic, None);
            assert_eq!(item.publication.tx, h(71));
            assert_eq!(item.approval.signature, vec![71]);
            assert_eq!(item.latest_generation, item.entry.start.generation);
            assert_eq!(item.entry.stored, 10);
            assert_eq!(item.entry.parts.len(), 1);
            assert_eq!(item.release.fees.refund, 10);
            let (costs, id) = item.refund_terms()?;
            assert_eq!(id, refund);
            assert_eq!((costs.unused_delivery, costs.unused_judgment, costs.unused_storage), (5, 5, 0));
            let d = item.balance;
            assert_eq!((d.opening, d.burned, d.due, d.held), (30, 10, 15, 5));
            assert_eq!(d.prior(5, 10)?.other_obligations, item.amount);
            assert!(d.prior(5, 15).is_err());
            held.push((item.reserve_id, item.amount));
            Ok(())
        })
        .unwrap();
        let reserve = book.service_records(id).unwrap().storage_id(h(31), 5).unwrap();
        assert_eq!(held, [(reserve, 5)]);
        assert!(StorageOriginals::visit(&restored, &records[2..], None, |_| Ok(())).is_err());
        assert!(StorageOriginals::visit(&restored, &records[..2], None, |_| Ok(())).is_err());
        let mut wrong = records.clone();
        let Record::Publish(_, wrong_approvals) = &mut wrong[1].record else { unreachable!() };
        wrong_approvals[0].actor = h(99);
        assert!(StorageOriginals::visit(&restored, &wrong, None, |_| Ok(())).is_err());
        let mut repriced = records.clone();
        let Record::Publish(a, _) = &mut repriced[1].record else { unreachable!() };
        a.lease.quotes[0].1.providers[0].bytes += 1;
        assert!(StorageOriginals::visit(&restored, &repriced, None, |_| Ok(())).is_err());

        for change in 0..5 {
            let mut sibling = records.clone();
            let Record::Publish(a, _) = &mut sibling[1].record else { unreachable!() };
            match change {
                0 => a.economic.as_mut().unwrap().1.block = h(123),
                1 => a.economic.as_mut().unwrap().0 = h(124),
                2 => a.lease.retained_until_ms -= 1,
                3 => a.lease.manifest = h(125),
                _ => {
                    let Record::First(_, _, body) = &mut sibling[2].record else { unreachable!() };
                    body[0] ^= 1;
                }
            }
            assert!(StorageOriginals::visit(&restored, &sibling, Some(inventory), |_| panic!("unmatched reserve")).is_err());
        }

        // Prior to the economic publication, one signed G14 start
        // supplies both roles. No second signature or reserve is owed.
        let start_at = Position { block: h(75), ms: book.times.g14.unwrap().notice_end, ..records[2].at };
        let (mut early, tail) = upload::test_filing_at(Some(start_at));
        early.scope.suppliers = signed;
        early.times.lease = signed;
        let mut initial = records[2].clone();
        let e = &early.entries[&tail.case];
        initial.at = e.origin;
        initial.record = Record::First(e.start.clone(), approvals.to_vec(), e.parts[0].data.clone());
        early.sweep(Position { ms: tail.accepted.ms + 1, ..at }, &[(tail.case, BTreeSet::new())].into()).unwrap();
        let mut early_shares = 0;
        StorageOriginals::visit(&early, &[records[0].clone(), initial], None, |item| {
            let [start, publication] = item.publication_origins();
            assert_eq!(start, publication);
            assert_eq!(item.start_approval, item.approval);
            early_shares += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(early_shares, 1);

        let (_, mut reused, prior) = upload::test_reused_slot();
        reused.scope.suppliers = signed;
        reused.times.lease = signed;
        let mut old = records[2].clone();
        old.at = reused.entries[&prior.case].origin;
        let mut current = old.clone();
        let fresh = &reused.entries[&reused.slots[&0].case];
        current.at = fresh.origin;
        current.tx = h(88);
        current.ordinary = fresh.ordinary_source;
        current.locked = Some((fresh.start.source, 30));
        current.record = Record::First(fresh.start.clone(), approvals.to_vec(), fresh.parts[0].data.clone());
        let history = [records[0].clone(), records[1].clone(), old, current];
        let mut rows = Vec::new();
        StorageOriginals::visit(&reused, &history, None, |item| {
            rows.push((item.entry.start.source, item.entry.start.generation, item.latest_generation, item.amount));
            Ok(())
        })
        .unwrap();
        assert_eq!(rows, [(h(23), 1, 2, 5)]);
        // Both First records and their deposits still match. A previous
        // release on the successor's own block could not have freed the
        // slot yet. A quiet previous block at the same time did.
        let mut premature = reused.clone();
        let old = premature.releases.get_mut(&prior.case).unwrap();
        assert_eq!(old.accepted.ms, history[3].at.ms);
        old.accepted.block = history[3].at.block;
        premature.checked_release(prior.case).unwrap();
        assert!(premature.check_delivery_carriers(&history).is_err());
        let mut wrong_slot = reused.clone();
        wrong_slot.slots.get_mut(&0).unwrap().first_second -= 1;
        assert!(wrong_slot.check_delivery_carriers(&history).is_err());
        records[2].locked = Some((h(99), 30));
        assert!(StorageOriginals::visit(&restored, &records, None, |_| Ok(())).is_err());
    }
}
