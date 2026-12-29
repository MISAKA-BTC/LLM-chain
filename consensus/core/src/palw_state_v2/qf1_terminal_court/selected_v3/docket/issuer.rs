//! Reconstruct the provider statement on the selected parent. These
//! reads cannot create a PublicationReceipt or choose its future position.
use super::*;
use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN};
use court::{accepted::Announcement, upload::Approval};

fn next_announcement(
    row: &Selected,
    limits: court::Limits,
    now: Observed,
    first: Option<(Position, bool)>,
    economic: bool,
) -> io::Result<(Hash64, Option<(Hash64, Position)>)> {
    let (approved, g14) = row.g14.ok_or(io::ErrorKind::WouldBlock)?;
    if !now.follows(approved)
        || !now.follows(row.original)
        || row.locked.is_some()
        || row.missed.is_some()
        || g14 == Hash64::default()
        || now.ms > limits.publication_ms
    {
        return Err(invalid());
    }
    match (economic, first) {
        (false, None) if now.ms <= limits.latest_g14_ms => Ok((g14, None)),
        (true, Some((at, false))) => {
            let (certified, id) = row.certificate.ok_or(io::ErrorKind::WouldBlock)?;
            if !now.follows(certified)
                || at.ms > now.ms
                || at.ms < approved.ms
                || at.ms > limits.latest_g14_ms
                || at.block == Hash64::default()
                || id == Hash64::default()
            {
                return Err(invalid());
            }
            Ok((g14, Some((id, at))))
        }
        (true, None) => Err(io::ErrorKind::WouldBlock.into()),
        _ => Err(invalid()),
    }
}

fn publication_bytes(statement: &Announcement) -> io::Result<usize> {
    // TAG, Publish discriminant, announcement and a fixed-size approval
    // for every provider. Check the full cost before requesting signatures.
    let n = statement.lease.providers.len();
    let rows = n.checked_mul(64 + 4 + MLDSA87_SIGNATURE_LEN).ok_or_else(invalid)?;
    borsh::object_length(statement)?.checked_add(court::TAG.len() + 1 + 4).and_then(|v| v.checked_add(rows)).ok_or_else(invalid)
}

/// The economic announcement adds the selected C1 id and the first
/// receipt position to the same signed lease. A G14-only fit is insufficient.
pub(super) fn check_publication_room(a: &Announcement, cap: u32) -> io::Result<usize> {
    let mut size = publication_bytes(a)?;
    if a.economic.is_none() {
        let pair = borsh::object_length(&(a.claim, (a.original, 0u32, 0u32, 0u64)))?;
        size = size.checked_add(pair).ok_or_else(invalid)?;
    }
    if size > cap as usize {
        return Err(invalid());
    }
    Ok(size)
}

impl State {
    /// Return only the existing signed statement, its exact message and
    /// inclusive deadline. The caller explicitly chooses the phase: a
    /// retry at another cut must not silently sign the next announcement.
    pub fn gc2_publication_statement_v3(
        &self,
        claim: Hash64,
        reservation: Hash64,
        lease: &Lease,
        economic: bool,
    ) -> io::Result<(Announcement, Hash64, u64)> {
        let (statement, scope, _) = self.provider_statement(claim, reservation, lease, economic)?;
        let (a, deadline) = statement;
        let message = court::hash(court::TAG, &(scope, &a))?;
        Ok((a, message, deadline))
    }

    /// Reopen all selected inputs before returning the literal carrier.
    /// Only the ordinary funded transaction can subsequently be accepted.
    pub fn gc2_publication_payload_v3(
        &self,
        reservation: Hash64,
        expected: &Announcement,
        approvals: Vec<Approval>,
    ) -> io::Result<Vec<u8>> {
        let ((a, _), scope, keys) =
            self.provider_statement(expected.claim, reservation, &expected.lease, expected.economic.is_some())?;
        if &a != expected {
            return Err(invalid());
        }
        upload::authorize(&(scope, &a), &keys, &approvals)?;
        let size = publication_bytes(&a)?;
        let raw = Record::Publish(a, approvals).payload()?;
        if raw.len() != size || court::accepted::authorization_count(&raw)? != keys.len() {
            return Err(invalid());
        }
        Ok(raw)
    }

    fn provider_statement(
        &self,
        claim: Hash64,
        reservation: Hash64,
        lease: &Lease,
        economic: bool,
    ) -> io::Result<((Announcement, u64), court::Scope, BTreeMap<Hash64, Vec<u8>>)> {
        let checked = self.court_selection_with_commitment(claim)?.ok_or(io::ErrorKind::WouldBlock)?;
        let row = &checked.row;
        let c = &checked.contract;
        let now = Observed::new(self.last_point().ok_or_else(invalid)?, self)?;
        let authority = court::registration::by_id(c.scope.profile, checked.registered.accepted_daa)?.ok_or_else(invalid)?;
        if row.reservation != reservation
            || row.claim != claim
            || lease.providers.len() > authority.signer_keys.len()
            || borsh::object_length(lease)? > authority.context_limit as usize
        {
            return Err(invalid());
        }
        lease.check(c, authority)?;
        let journal = self.checked_docket_v3(claim)?;
        if journal.as_ref().is_some_and(|(j, contract)| contract != c || j.lease != *lease || !j.covers(now.ms)) {
            return Err(invalid());
        }
        let first = journal.as_ref().map(|(j, _)| (j.g14.supply_start, j.economic.is_some()));
        let (g14, certificate) = next_announcement(row, c.limits, now, first, economic)?;
        let a = Announcement { claim, original: row.original.block, g14, lease: lease.clone(), economic: certificate };
        let maximum = check_publication_room(&a, authority.context_limit)?;
        if let Some((j, _)) = journal {
            // The retained G14 frame already reserves the economic receipt.
            capacity_for_journal(c, 0, &j, &j.balances)?;
        } else {
            headroom::check_publications(c, &a, maximum)?;
        }
        let keys = principals(authority, lease.providers.iter().copied())?;
        if keys.values().any(|key| key.len() != MLDSA87_PUBKEY_LEN) {
            return Err(invalid());
        }
        origin::reopen_checked(&checked)?;
        let deadline = if economic { c.limits.publication_ms } else { c.limits.latest_g14_ms };
        Ok(((a, deadline), c.scope, keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplier_cannot_reannounce_or_infer_the_supply_position_from_c1() {
        let h = Hash64::from_u64_word;
        let at = |b, ms| Observed { block: h(b), daa: 7, ms };
        let row = Selected {
            reservation: h(1),
            claim: h(2),
            original: at(3, 110),
            work: h(4),
            g14: Some((at(5, 120), h(6))),
            certificate: Some((at(7, 130), h(8))),
            adverse: None,
            missed: None,
            locked: None,
        };
        let limits = super::super::super::tests::limits();
        let first = Position { block: h(9), group: 2, order: 11, ms: 150 };
        let first_only = Some((first, false));
        assert_eq!(next_announcement(&row, limits, at(10, 200), None, false).unwrap(), (h(6), None));
        assert!(next_announcement(&row, limits, at(10, 201), None, false).is_err());
        assert!(next_announcement(&row, limits, at(10, 200), None, true).is_err());
        assert!(next_announcement(&row, limits, at(10, 200), first_only, false).is_err());
        assert_eq!(next_announcement(&row, limits, at(10, 300), first_only, true).unwrap(), (h(6), Some((h(8), first))));
        assert!(next_announcement(&row, limits, at(10, 301), first_only, true).is_err());
        assert!(next_announcement(&row, limits, at(10, 300), Some((first, true)), true).is_err());
        let detached = Selected { certificate: None, ..row };
        assert!(next_announcement(&detached, limits, at(10, 300), first_only, true).is_err());
    }
}
