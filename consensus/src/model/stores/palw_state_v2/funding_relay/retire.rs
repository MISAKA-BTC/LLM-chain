//! Expired, redundant relay payloads only. The actual row pair, fee,
//! reservations, settlements, nonce and journal remain in their old formats.
//! A missing archive is never evidence of an unbound or discharged account.
use super::*;
use kaspa_consensus_core::{
    palw_native_resource_v1::NativeDemandLeaseV1,
    palw_positive_assignment_funds_v2::assignment_tx_precedes_v2,
    palw_positive_funding_relay_v2::{
        FundingRelayBodyErrorV2, funding_relay_carrier_matches_v2, verify_funding_relay_package_signatures_v2,
    },
    palw_positive_rows_v2::restore::PositiveAuxRowsV2,
    palw_state_v2::PalwStateCarriageV2,
};
use misaka_palw_positive_contract::{
    assignment::{funding_relay::RelayFundingPurposeV2, funding_relay_rows::FundingRelayCustodyRowV2},
    native::NativeRowKey,
    rows::{NativeHash64, NativeOutpoint},
};
use std::ops::Bound::{Excluded, Included, Unbounded};

pub(crate) type Resume = Option<(NativeOutpoint, RelayFundingPurposeV2)>;
const PAGE: usize = 8;

pub(crate) struct Page {
    pub(crate) next: Resume,
    records: [Option<(Digest, Digest, FundingRelayCarrierFeesV2)>; PAGE],
    _scratch: NativeDemandLeaseV1,
}

pub(super) fn required(aux: &PositiveAuxRowsV2, row: NativeRowKey) -> StoreResult<NativeRowBody> {
    let k = row.encode();
    let value = aux.get(&(KERNEL_AUX_TABLE, k.clone())).ok_or_else(|| capacity("missing retirement link"))?;
    Ok(NativeRowValue::decode(&k, value).map_err(|_| invalid("corrupt retirement link"))?.body)
}

fn covered(checkpoint: u64, retention: u64, rollback: u64, drained: Option<u64>) -> bool {
    checkpoint > retention && drained.is_none_or(|end| end.checked_add(rollback).is_some_and(|until| checkpoint > until))
}

fn released(
    aux: &PositiveAuxRowsV2,
    auth: &FundingRelayAuthorizationRowV2,
    custody: &FundingRelayCustodyRowV2,
    checkpoint: u64,
) -> StoreResult<bool> {
    custody.check_pair(auth).map_err(|_| invalid("retained relay pair disagrees"))?;
    let rollback = auth.policy.rollback_margin_daa;
    if !covered(checkpoint, custody.retention_until_daa, rollback, None) || checkpoint <= auth.terms.funding_admission_before_daa {
        return Ok(false);
    }
    let Some(binding) = custody.binding else {
        return Ok(!custody.pending_slot_occupied(auth, checkpoint).map_err(|_| invalid("retired pending slot"))?);
    };
    if !auth.origin.in_earlier_block_than(binding.origin) {
        return Err(invalid("binding lacks prior accepted custody"));
    }
    // A moved cursor is not drained. Keep every predecessor until the final
    // debit itself is beyond the retained rollback horizon.
    let id = auth.terms.assignment;
    let settlement = match custody.purpose {
        RelayFundingPurposeV2::PosterA => {
            let NativeRowBody::AssignmentFunding(row) = required(aux, NativeRowKey::AssignmentFunding(id))? else {
                return Err(invalid("wrong Assignment account kind"));
            };
            if row.original_outpoint != binding.original_funding || row.payer_key != auth.payer_key {
                return Err(invalid("wrong Assignment relay owner"));
            }
            if row.current_outpoint.is_some() || row.remaining().map_err(|_| invalid("Assignment balance"))? != 0 {
                return Ok(false);
            }
            row.last_settlement
        }
        RelayFundingPurposeV2::CaseC => {
            let NativeRowBody::AssignmentUse(used) = required(aux, NativeRowKey::AssignmentUse(id))? else {
                return Err(invalid("wrong Case binding kind"));
            };
            let NativeRowBody::Funding(row) = required(aux, NativeRowKey::Funding(used.case))? else {
                return Err(invalid("wrong Case account kind"));
            };
            if row.original_outpoint != binding.original_funding
                || row.payer_key != auth.payer_key
                || row.consent.id().0 != binding.original_contract
            {
                return Err(invalid("wrong Case relay owner"));
            }
            if row.current_outpoint.is_some() || [row.fee, row.capital, row.surplus].iter().any(|leg| leg.remaining != 0) {
                return Ok(false);
            }
            row.last_settlement
        }
        RelayFundingPurposeV2::ProverJoin => {
            let Some((last, retention, margin)) = PalwStateCarriageV2::drained_join_in_aux_v2(aux, auth, custody) else {
                return Ok(false);
            };
            return Ok(covered(checkpoint, retention, margin, Some(last.accepted_daa)));
        }
    };
    let last = settlement.ok_or_else(|| capacity("missing final settlement"))?;
    if !assignment_tx_precedes_v2(binding.origin, last.origin) {
        return Err(invalid("final settlement does not follow the binding"));
    }
    Ok(covered(checkpoint, custody.retention_until_daa, rollback, Some(last.origin.accepted_daa)))
}

impl Page {
    pub(crate) fn empty(&self) -> bool {
        self.records.iter().all(Option::is_none)
    }
}

impl DbPalwStateV2Store {
    /// Unlike the live payment reader, a recovery read can encounter a
    /// legitimately collected duplicate. The fee record is never collected.
    /// Recompute eligibility using the actual retention checkpoint and all
    /// selected payments. A missing payload alone proves nothing.
    pub(crate) fn check_restored_relay_material_v2(
        &self,
        aux: &PositiveAuxRowsV2,
        auth: &FundingRelayAuthorizationRowV2,
        custody: &FundingRelayCustodyRowV2,
        checkpoint: impl FnOnce() -> StoreResult<u64>,
    ) -> StoreResult<()> {
        custody.check_pair(auth).map_err(|_| invalid("retained relay pair differs"))?;
        if let Some(raw) = self.db.get_pinned(key(auth.material.digest))? {
            if !funding_relay_carrier_matches_v2(&custody.registration_body(auth), raw.as_ref()) {
                return Err(invalid("retained relay payload differs from both signed rows"));
            }
        } else if !released(aux, auth, custody, checkpoint()?)? {
            return Err(capacity("required relay carrier not yet available"));
        }
        self.read_funding_relay_charge_v2(auth)?.ok_or_else(|| capacity("required relay fee not yet available"))?;
        Ok(())
    }

    /// Called outside the publication lock on a verified pruning snapshot.
    /// Scan only row 19, with independent point reads into the very same root.
    pub(crate) fn plan_relay_retirement_v2(
        &self,
        state: &PalwStateCarriageV2,
        checkpoint: u64,
        cursor: Resume,
    ) -> StoreResult<Option<Page>> {
        let Some(route) = &state.kernel_route else { return Ok(None) };
        let scratch = (8 * size_of::<NativeRowValue>() + 3 * size_of::<FundingRelayRegistrationBodyV2>() + 16 * 1024) as u64;
        let lease = reserve_native_requests_v1(scratch)
            .map_err(|why| capacity(&why.to_string()))?
            .ok_or_else(|| capacity("relay retirement workspace"))?;
        let mut page = Page { next: None, records: [None; PAGE], _scratch: lease };
        let first = NativeOutpoint { transaction: NativeHash64([0; 64]), index: 0 };
        let prefix = NativeRowKey::FundingRelayAuthorization { funding: first, purpose: RelayFundingPurposeV2::PosterA }.encode();
        let start = match cursor {
            Some((funding, purpose)) => {
                Excluded((KERNEL_AUX_TABLE, NativeRowKey::FundingRelayAuthorization { funding, purpose }.encode()))
            }
            None => Included((KERNEL_AUX_TABLE, prefix.clone())),
        };
        let aux = &route.aux;
        let mut last = None;
        for (i, ((table, k), value)) in aux.range((start, Unbounded)).take(PAGE + 1).enumerate() {
            if *table != KERNEL_AUX_TABLE || !k.starts_with(&prefix[..5]) {
                break;
            }
            if i == PAGE {
                page.next = last;
                break;
            }
            let NativeRowBody::FundingRelayAuthorization(auth) =
                NativeRowValue::decode(k, value).map_err(|_| invalid("retirement authorization"))?.body
            else {
                return Err(invalid("wrong retirement authorization kind"));
            };
            let funding = auth.terms.funding_outpoint;
            let purpose = auth.terms.funding_purpose;
            last = Some((funding, purpose));
            let NativeRowBody::FundingRelayCustody(custody) = required(aux, NativeRowKey::FundingRelayCustody { funding, purpose })?
            else {
                return Err(invalid("wrong retirement custody kind"));
            };
            if !released(aux, &auth, &custody, checkpoint)? {
                continue;
            }
            let Some(raw) = self.db.get_pinned(key(auth.material.digest))? else { continue };
            let body = custody.registration_body(&auth);
            if !funding_relay_carrier_matches_v2(&body, raw.as_ref()) {
                return Err(invalid("retirement carrier differs from the signed rows"));
            }
            verify_funding_relay_package_signatures_v2(&body, &auth.payer_key, auth.physical.max_heap_bytes).map_err(|e| match e {
                FundingRelayBodyErrorV2::Native(_) => capacity("retirement signatures"),
                FundingRelayBodyErrorV2::Contract(_) => invalid("retirement signatures"),
            })?;
            let fees = self.read_funding_relay_charge_v2(&auth)?.ok_or_else(|| capacity("retirement charge absent"))?;
            page.records[i] = Some((auth.material.digest, auth.metadata_charge.digest, fees));
        }
        Ok(Some(page))
    }

    /// Detect replacement or damage to the served bytes at an unchanged
    /// block/root. Hash outside the global store and cache locks.
    pub(crate) fn relay_snapshot_matches_v2(
        &self,
        served: &std::sync::Arc<kaspa_consensus_core::palw_native_resource_v1::NativeStateCarriageV1>,
    ) -> StoreResult<bool> {
        let (block, root, digest) = {
            let Some(cache) = self.pruning_snapshot_cache.try_lock() else { return Ok(false) };
            let Some((block, root, digest, cached)) = cache.as_ref() else { return Ok(false) };
            if !std::sync::Arc::ptr_eq(served, cached) {
                return Ok(false);
            }
            (*block, *root, *digest)
        };
        self.with_pinned_tip_v1(true, |record| {
            Ok((record.block, record.state_root) == (block, root) && super::super::wire_digest(record.carriage_borsh) == digest)
        })
        .map(|value| value.unwrap_or(false))
    }

    /// Hold the import generation, retention checkpoint and PALW writer.
    /// Only the large redundant bytes are reclaimable. A restart scans from
    /// the beginning; the old signature-bearing archive reader still requires
    /// actual raw bytes for every pending, live operation.
    pub(crate) fn retire_relay_page_v2(&self, page: &Page) -> StoreResult<usize> {
        use misaka_palw_positive_contract::assignment::funding_relay::FUNDING_RELAY_MAX_BODY_BYTES_V2;
        let mut batch = WriteBatch::default();
        let mut count = 0;
        for &(digest, charge, fees) in page.records.iter().flatten() {
            let Some(raw) = self.db.get_pinned(key(digest))? else { continue };
            let body = raw
                .strip_prefix(&[1, 0, 176])
                .and_then(|bytes| FundingRelayRegistrationBodyV2::decode(bytes, FUNDING_RELAY_MAX_BODY_BYTES_V2 as u64).ok())
                .ok_or_else(|| invalid("retirement carrier changed"))?;
            let fee = self.db.get_pinned(key(charge))?.ok_or_else(|| capacity("retirement fee disappeared"))?;
            if digest == charge || body.material_id() != digest || fee.as_ref() != &fees.archive_bytes()[..] {
                return Err(invalid("retirement archive changed"));
            }
            batch.delete(key(digest));
            count += 1;
        }
        if count != 0 {
            self.db.write(batch)?;
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retirement_requires_a_distinct_later_debit_even_on_a_tied_daa() {
        use misaka_palw_positive_contract::rows::AcceptedOrigin;
        let binding = AcceptedOrigin {
            accepting_block: NativeHash64([1; 64]),
            carrier_block: NativeHash64([1; 64]),
            carrier_transaction: NativeHash64([2; 64]),
            accepted_blue_score: 9,
            accepted_daa: 7,
            accepted_tx_ordinal: 2,
            event_ordinal: 0,
        };
        let payment = AcceptedOrigin { carrier_transaction: NativeHash64([3; 64]), accepted_tx_ordinal: 3, ..binding };
        assert!(assignment_tx_precedes_v2(binding, payment));
        for changed in [
            AcceptedOrigin { accepted_tx_ordinal: 1, ..payment },
            AcceptedOrigin { carrier_transaction: binding.carrier_transaction, ..payment },
            AcceptedOrigin { accepting_block: NativeHash64([4; 64]), ..payment },
            AcceptedOrigin { accepted_daa: 8, ..payment },
        ] {
            assert!(!assignment_tx_precedes_v2(binding, changed));
        }
    }

    #[test]
    fn unused_and_drained_relay_gc_waits_for_both_custody_and_the_final_debit_rollback() {
        assert!(!covered(101, 101, 5, None));
        assert!(covered(102, 101, 5, None));
        assert!(!covered(102, 101, 5, Some(100)));
        assert!(!covered(105, 101, 5, Some(100)));
        assert!(covered(106, 101, 5, Some(100)));
        assert!(!covered(106, 109, 5, Some(100)));
        assert!(!covered(u64::MAX, 101, 5, Some(u64::MAX - 1)));
    }
}
