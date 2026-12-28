//! Derive the first closure's issued set from selected native rows. The
//! response identifier used for the once marker and the manifest unit's
//! (purpose, id) need not coincide, e.g. a later retention confirmation.
use super::*;
use crate::palw_positive_rows_v2::{PositiveRowErrorV2, assignment::PositiveAssignmentRowsV2, restore::visit_assigned_sources_v2};
use misaka_palw_positive_contract::identity::principal;

fn subject(id: AssignmentId, proof: AcceptedMaterial, party: PrincipalId) -> [u8; 64] {
    PalwSettlementObligationV1::assignment_service_v2(id, proof.digest, party).id_v1()
}

struct Services<'a> {
    pending: BTreeMap<[u8; 64], (usize, &'a Unit)>,
    issued: Vec<Issued>,
}

impl<'a> Services<'a> {
    fn new(id: AssignmentId, services: impl Iterator<Item = &'a [Unit]>) -> Option<Self> {
        let mut pending = BTreeMap::new();
        let mut issued = Vec::new();
        for (i, units) in services.enumerate() {
            issued.push(Issued::new());
            for u in units {
                if pending.insert(subject(id, u.proof, u.party), (i, u)).is_some() {
                    return None;
                }
            }
        }
        Some(Self { pending, issued })
    }

    fn observe(
        &mut self,
        id: AssignmentId,
        expected: usize,
        proof: AcceptedMaterial,
        party: PrincipalId,
        recipient: Digest,
        amount: u64,
        paid: bool,
    ) -> Option<()> {
        let (index, unit) = self.pending.remove(&subject(id, proof, party))?;
        if index != expected
            || unit.proof != proof
            || unit.party != party
            || unit.recipient != recipient
            || unit.amount != amount
            || amount == 0
            || (paid && !self.issued.get_mut(index)?.insert((unit.purpose, unit.id.0)))
        {
            return None;
        }
        Some(())
    }
}

// Only the original data-source worker earns fixed metadata charges.
// An accepted Open/Join has an admission charge even when the final
// retention check fails. Other services belong to the separate Case.
pub(super) fn fixed_units(
    units: &[Unit],
    start: misaka_palw_positive_contract::rows::AcceptedOrigin,
    provider: PrincipalId,
    recipient: Digest,
    window: Window,
) -> Option<()> {
    let admission = units.first()?;
    if start.accepted_daa >= window.check_at
        || units.len() > 2
        || admission.purpose != 0
        || admission.proof.origin != start
        || admission.id != admission.proof.digest
        || units.iter().any(|u| u.party != provider || u.recipient != recipient || u.id != admission.id)
    {
        return None;
    }
    if let Some(check) = units.get(1) {
        if check.purpose != 1
            || check.position <= admission.position
            || !precedes(start, check.proof.origin)
            || !(window.check_at..window.refund_at).contains(&check.proof.origin.accepted_daa)
        {
            return None;
        }
    }
    Some(())
}

impl Closed<'_> {
    pub(super) fn prior_payments(&self, rooted: &PositiveAssignmentRowsV2, window: Window) -> Option<Vec<Issued>> {
        use AssignmentSettlementFundingV2 as F;
        use AssignmentSettlementLegV2 as L;
        let a = &rooted.assignment;
        let id = a.id();
        let route = self.prefix.kernel_route_state_v1()?;
        let poster = self.accounts.first()?;
        let provider = principal(&a.worker_key);
        let recipient = Digest(kaspa_hashes::blake2b_512_address_payload(&a.worker_key).as_bytes());
        fixed_units(poster.service, a.origin, provider, recipient, window)?;
        let mut joins = BTreeMap::new();
        for (i, account) in self.accounts.iter().enumerate().filter(|(_, acc)| acc.purpose == Purpose::ProverJoin) {
            let key = (account.original.transaction.0, account.original.index);
            if joins.insert(key, i).is_some() {
                return None;
            }
        }
        let mut services = Services::new(id, self.accounts.iter().map(|a| a.service))?;
        let mut worker = 0u64;
        let mut prefix = NativeRowKey::AssignmentSettlement {
            assignment: id,
            leg: L::WorkerPayment,
            party: PrincipalId(Digest([0; 64])),
            ordinal: 0,
        }
        .encode();
        prefix.truncate(prefix.len() - 73);
        let rows = PositiveRowsV2::new(self.prefix);
        for ((table, key), bytes) in route.aux.range((KERNEL_AUX_TABLE, prefix.clone())..) {
            if *table != KERNEL_AUX_TABLE || !key.starts_with(&prefix) {
                break;
            }
            let NativeRowBody::AssignmentSettlement(s) = NativeRowValue::decode(key, bytes).ok()?.body else { return None };
            validate_assignment_once_reference_v2(&route.aux, &s).ok()?;
            if s.assignment != id || !precedes(s.origin, poster.close.origin) {
                return None;
            }
            match s.leg {
                L::ServiceFee => {
                    let (i, start) = match s.funding {
                        F::Poster => (0, a.origin),
                        F::Prover(prover) => {
                            let NativeRowBody::AssignmentProverFunding(f) =
                                rows.read(NativeRowKey::AssignmentProverFunding { assignment: id, prover }).ok()??.body
                            else {
                                return None;
                            };
                            let index = *joins.get(&(f.original_outpoint.transaction.0, f.original_outpoint.index))?;
                            (index, f.funding_origin)
                        }
                    };
                    if (start != s.receipt.origin && !precedes(start, s.receipt.origin)) || !precedes(s.receipt.origin, s.origin) {
                        return None;
                    }
                    services.observe(id, i, s.receipt, s.party, s.recipient, s.amount, true)?;
                }
                L::WorkerPayment => {
                    // The approved destination comes from the worker bond at
                    // Result acceptance, not the provider's source-fee script.
                    if s.funding != F::Poster
                        || s.ordinal != 0
                        || s.party != principal(&a.worker_key)
                        || poster.outcome != Outcome::Success(s.recipient)
                        || s.amount != a.bundle.terms.worker_reward
                        || !precedes(rooted.use_row?.origin, s.receipt.origin)
                        || !precedes(s.receipt.origin, s.origin)
                    {
                        return None;
                    }
                    worker = worker.checked_add(s.amount)?;
                }
                L::CapitalReturn | L::Refund | L::Burn => {}
            }
        }
        if worker != rooted.funding.worker.paid {
            return None;
        }

        if let Some(u) = rooted.use_row {
            use crate::palw_positive_court_v2::coordinator::native_body::SOURCE_RESPONSE_BODY_OVERHEAD_V2;
            let mut responses = BTreeMap::new();

            // Only index response carriers after the exact same archive has
            // passed the native decoder, geometry, fee and payment replay.
            for record in self.consumed?.records().iter().skip(1) {
                let c = record.carriage();
                let body = c.transaction().payload.get(3..)?;
                if body.get(4) != Some(&4) {
                    continue;
                }
                let n = u64::try_from(body.len()).ok()?.checked_sub(SOURCE_RESPONSE_BODY_OVERHEAD_V2)?;
                let due = self.open.native_preimages.case_fees.source_unit_due(n).ok()?;
                let at = c.origin();
                if responses.insert(at.carrier_transaction.0, (at, due)).is_some() {
                    return None;
                }
            }
            visit_assigned_sources_v2(&route.aux, &u, provider, |r, debit| {
                let wrong = PositiveRowErrorV2::InconsistentLinks;
                let (at, amount) = responses.remove(&r.response.digest.0).ok_or(wrong)?;
                if at != r.response.origin
                    || debit.is_some_and(|(_, n)| n != amount)
                    || r.settlement.is_some_and(|m| !precedes(m.origin, poster.close.origin))
                {
                    return Err(wrong);
                }
                services.observe(id, 1, r.response, provider, recipient, amount, debit.is_some()).ok_or(wrong)
            })
            .ok()?;
            if !responses.is_empty() {
                return None;
            }
        }
        // A surviving once marker without the corresponding settlement
        // row is a missing original, not an outstanding new entitlement.
        if services.pending.keys().any(|key| route.aux.contains_key(&(PALW_SETTLEMENT_ONCE_TABLE_V1, key.to_vec()))) {
            return None;
        }
        Some(services.issued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::identity::PUBKEY_BYTES;

    #[test]
    fn fixed_metadata_remains_with_the_initial_worker_across_every_join() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let start = row.funding_origin;
        let window = Window::new(30, 40, 10, 5, 40, 30, 29).unwrap();
        let first = Unit {
            account: row.original_outpoint,
            purpose: 0,
            id: row.reservation.digest,
            party: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            amount: 4,
            proof: row.reservation,
            position: 5,
        };
        let mut retained = Unit { purpose: 1, position: 6, ..first };
        retained.proof.digest = Digest([21; 64]);
        retained.proof.origin.accepting_block.0[0] ^= 1;
        retained.proof.origin.accepted_blue_score += 1;
        retained.proof.origin.accepted_daa = window.check_at;
        let valid = |units: &[Unit]| fixed_units(units, start, first.party, first.recipient, window).is_some();
        assert!(valid(&[first]));
        assert!(valid(&[first, retained]));
        assert!(!valid(&[]));
        assert!(!valid(&[retained]));
        assert!(!valid(&[first, Unit { party: PrincipalId(Digest([88; 64])), ..retained }]));
        assert!(!valid(&[first, Unit { recipient: Digest([88; 64]), ..retained }]));
        assert!(!valid(&[first, Unit { id: Digest([88; 64]), ..retained }]));
        retained.proof.origin.accepted_daa = window.refund_at;
        assert!(!valid(&[first, retained]));
    }

    #[test]
    fn prior_service_payment_cannot_be_moved_to_an_equal_value_unit_or_a_join() {
        let (row, ..) = fixture(&[2; PUBKEY_BYTES]);
        let id = row.assignment;
        let first = Unit {
            account: row.original_outpoint,
            purpose: 1,
            id: Digest([7; 64]),
            party: row.authorization.payer,
            recipient: row.authorization.refund_payload,
            amount: 4,
            proof: row.reservation,
            position: 5,
        };
        let next =
            Unit { id: Digest([9; 64]), proof: AcceptedMaterial { digest: Digest([10; 64]), ..first.proof }, position: 6, ..first };
        let a = [first, next];
        let make = || Services::new(id, [a.as_slice(), &[]].into_iter()).unwrap();
        let mut prior = make();
        let record = |s: &mut Services<'_>, i, u: Unit, paid| s.observe(id, i, u.proof, u.party, u.recipient, u.amount, paid);
        record(&mut prior, 0, first, true).unwrap();
        record(&mut prior, 0, next, false).unwrap();
        assert_eq!(prior.issued[0], Issued::from([(first.purpose, first.id.0)]));
        assert!(prior.issued[1].is_empty());
        assert!(record(&mut prior, 0, first, true).is_none());
        assert!(record(&mut make(), 1, first, true).is_none());
        let mut other = first;
        other.proof.origin.accepted_tx_ordinal += 1;
        for wrong in [
            other,
            Unit { amount: 3, ..first },
            Unit { recipient: Digest([42; 64]), ..first },
            Unit { party: PrincipalId(Digest([43; 64])), ..first },
        ] {
            assert!(record(&mut make(), 0, wrong, true).is_none());
        }
        let alias = Unit { id: next.id, ..first };
        assert!(Services::new(id, [a.as_slice(), std::slice::from_ref(&alias)].into_iter()).is_none());
    }
}
