//! Reconcile the bytes charged to each dedicated source with the exact
//! First and Next carriers in selected order. The book has already checked
//! the original part digests, price, upload clock and generation history.
//! These carriers establish delivery, never individual custody performance.
use super::*;
use crate::palw_native_resource_v1::reserve_native_pending_requests_v1;

#[derive(Default)]
struct Progress {
    generation: u64,
    next: usize,
    parts: usize,
    bytes: u64,
}

impl Progress {
    fn accept(&mut self, generation: u64, index: usize, parts: usize, bytes: usize, stored: u64) -> io::Result<()> {
        if index == 0 {
            if self.next != self.parts || self.generation.checked_add(1) != Some(generation) {
                return Err(invalid());
            }
            *self = Self { generation, parts, ..Default::default() };
        }
        if self.generation != generation || self.parts != parts || index != self.next || index >= parts {
            return Err(invalid());
        }
        self.bytes = self.bytes.checked_add(u64::try_from(bytes).map_err(|_| invalid())?).ok_or_else(invalid)?;
        self.next += 1;
        if self.bytes > stored || self.next == parts && self.bytes != stored {
            return Err(invalid());
        }
        Ok(())
    }
}

// Native admission used the ordered principal map. Rejoin that exact
// signer list without re-verifying signatures or allocating another map.
fn matches_filing_signers(start: &Start, approvals: &[Approval]) -> bool {
    let (a, b) = (start.claimant, start.payer);
    match approvals {
        [one] => a == b && one.actor == a,
        [left, right] => a != b && left.actor == a.min(b) && right.actor == a.max(b),
        _ => false,
    }
}

// Remember the last First in each slot, even after its final Next.
// Its outstanding reserve can coexist with the next generation only if
// the selected release had already freed the slot before that First.
type Cursor<'a> = (u32, Progress, Option<&'a upload::Entry>);

impl upload::Book {
    pub(crate) fn check_delivery_carriers(&self, records: &[Carrier]) -> io::Result<()> {
        self.checked_deliveries(records).map(drop)
    }

    // Only one cursor per occupied slot, even after many retired filings.
    // Match the full retained prefix before exposing the first reserve.
    pub(super) fn checked_deliveries<'a>(&self, records: &'a [Carrier]) -> io::Result<[Option<SignedSupply<'a>>; 2]> {
        let mut announcements = [None, None];
        let count = self.slots.len();
        if count > self.times.limits.parts.cases_per_claim as usize {
            return Err(invalid());
        }
        let mut progress = Vec::<Cursor<'_>>::new();
        let size = count.checked_mul(std::mem::size_of::<Cursor<'_>>()).ok_or_else(invalid)?;
        let lease = if size == 0 {
            None
        } else {
            reserve_native_pending_requests_v1(size as u64).map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why))?
        };
        progress.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        progress.extend(self.slots.keys().map(|&slot| (slot, Progress::default(), None)));
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        let mut filings = self.entries.len();
        for row in records {
            let (e, index, data) = match &row.record {
                Record::Publish(a, signatures) => {
                    let supply = (row, a, signatures.as_slice());
                    check_publication(self, supply, announcements[0])?;
                    if announcements[usize::from(a.economic.is_some())].replace(supply).is_some() {
                        return Err(invalid());
                    }
                    continue;
                }
                Record::First(s, approvals, body) => {
                    let e = self.entries.get(&s.case).ok_or_else(invalid)?;
                    let (publication, a, _) = announcements[usize::from(s.economic)].ok_or_else(invalid)?;
                    let lease = &a.lease;
                    let price = lease.quotes.binary_search_by_key(&s.bytes, |q| q.0).map_err(|_| invalid())?;
                    if publication.at != e.window.origin
                        || !matches_filing_signers(s, approvals)
                        || lease.quotes[price].1 != s.quote
                        || lease.providers.iter().copied().ne(s.quote.providers.iter().map(|p| p.recipient))
                        || &e.start != s
                        || e.ordinary_source != row.ordinary
                        || e.origin != row.at
                        || row.actor != s.payer
                        || row.locked != Some((s.source, s.quote.total()?))
                    {
                        return Err(invalid());
                    }
                    filings = filings.checked_sub(1).ok_or_else(invalid)?;
                    (e, 0, body)
                }
                Record::Next { case, generation, index, origin, data } => {
                    let e = self.entries.get(case).ok_or_else(invalid)?;
                    if *index == 0 || row.locked.is_some() || e.origin != *origin || e.start.generation != *generation {
                        return Err(invalid());
                    }
                    (e, *index as usize, data)
                }
            };
            let part = e.parts.get(index).ok_or_else(invalid)?;
            if row.profile != self.scope.profile
                || part.accepted != row.at
                || part.payer != row.actor
                || part.fee_recipient != row.receiver
                || &part.data != data
            {
                return Err(invalid());
            }
            let i = progress.binary_search_by_key(&e.start.slot, |p| p.0).map_err(|_| invalid())?;
            let (_, cursor, first) = &mut progress[i];
            if index == 0 {
                if let Some(release) = self.releases.get(&e.start.case) {
                    e.check_native_release(release)?;
                }
                if let Some(old) = first.replace(e) {
                    let cut = self.releases.get(&old.start.case).ok_or_else(invalid)?.accepted;
                    if cut.block == e.origin.block
                        || !e.origin.follows(cut)
                        || e.origin.ms / 1000 <= old.origin.ms / 1000
                        || e.start.source == old.start.source
                    {
                        return Err(invalid());
                    }
                }
            }
            cursor.accept(e.start.generation, index, e.parts.len(), data.len(), e.stored)?;
        }
        if filings != 0
            || announcements[0].is_some() != self.times.g14.is_some()
            || announcements[1].is_some() != self.times.economic.is_some()
            || progress.iter().zip(self.slots.values()).any(|((_, p, first), slot)| {
                p.generation != slot.generation
                    || p.next != p.parts
                    || first.is_none_or(|e| {
                        e.start.case != slot.case
                            || e.origin.ms / 1000 != slot.first_second
                            || slot.released != self.releases.get(&slot.case).map(|r| r.accepted.block)
                    })
            })
        {
            return Err(invalid());
        }
        Ok(announcements)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filing_approvers_are_ordered_and_collapse_only_for_the_same_principal() {
        let (book, last) = upload::test_filing_prefix();
        let mut start = book.entries[&last.case].start.clone();
        let mut principals = [start.claimant, start.payer].map(|actor| Approval { actor, signature: vec![1] });
        principals.sort_by_key(|p| p.actor);
        assert!(matches_filing_signers(&start, &principals));
        std::mem::swap(&mut start.claimant, &mut start.payer);
        assert!(matches_filing_signers(&start, &principals));
        assert!(!matches_filing_signers(&start, &principals[..1]));
        start.claimant = principals[0].actor;
        start.payer = start.claimant;
        assert!(matches_filing_signers(&start, &principals[..1]));
        assert!(!matches_filing_signers(&start, &principals[1..]));
        assert!(!matches_filing_signers(&start, &principals));
        assert!(!matches_filing_signers(&start, &[]));
    }

    #[test]
    fn an_older_part_cannot_follow_a_new_slot_generation_even_at_the_same_clock() {
        let mut a = Progress::default();
        let mut b = Progress::default();
        assert!(a.accept(2, 0, 1, 4, 4).is_err());
        assert!(a.accept(1, 1, 2, 4, 8).is_err());
        a.accept(1, 0, 2, 4, 8).unwrap();
        b.accept(1, 0, 2, 4, 8).unwrap();
        // The selected book charges a second part. A successor cannot
        // replace the missing carrier, even if the combined bytes match.
        assert!(a.accept(2, 0, 1, 4, 4).is_err());
        a.accept(1, 1, 2, 4, 8).unwrap();
        assert!(a.accept(3, 0, 1, 4, 4).is_err());
        a.accept(2, 0, 2, 4, 8).unwrap();
        assert!(a.accept(1, 1, 2, 4, 8).is_err());
        assert!(a.accept(2, 0, 2, 4, 8).is_err());
        b.accept(1, 1, 2, 4, 8).unwrap();
        a.accept(2, 1, 2, 4, 8).unwrap();
        assert!(a.accept(3, 0, 1, 4, 5).is_err());
    }
}
