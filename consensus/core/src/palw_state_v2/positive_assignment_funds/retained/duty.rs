//! Reconcile each retained first response with its actual earlier op3.
//! Reuse the chronological index to fold overlapping ranges at the end.
//! No per-unit expansion and no fabricated outcome for an unanswered duty.
use super::*;
use crate::{
    palw_positive_rows_v2::restore::check_replayed_unions_v2,
    palw_positive_source_geometry_v2::{PositiveSourceGeometryErrorV2, StoredUnitV2, TirSourceCatalogV2},
    palw_positive_source_v2::history::{response_body_data, signed_request_body_data},
};
use misaka_palw_positive_contract::{
    identity::RequestId,
    messages::{SourceKind, SourceRequest},
    rows::SourceUnionRow,
};

pub(super) struct Duty {
    at: AcceptedMaterial,
    request: SourceRequest,
    completed: u64,
}

fn opening_error(error: PositiveSourceGeometryErrorV2) -> io::Error {
    // Input sizes are checked before allocation. The borrowed decoder
    // reports a refused allocation separately from a malformed opening.
    match error {
        PositiveSourceGeometryErrorV2::Budget => unavailable(),
        _ => different(),
    }
}

fn position(event: AcceptedMaterial) -> (u64, u32) {
    (event.origin.accepted_blue_score, event.origin.accepted_tx_ordinal)
}

fn find<'a>(orders: &'a mut [Duty], id: RequestId, receipt: &ServiceReceiptRow) -> io::Result<&'a mut Duty> {
    let i = orders.binary_search_by_key(&position(receipt.duty), |d| position(d.at)).map_err(|_| different())?;
    let duty = &mut orders[i];
    let r = &duty.request;
    if duty.at != receipt.duty
        || r.id() != id
        || r.case != receipt.case
        || r.kind != receipt.kind
        || r.source != receipt.source
        || !(r.first..r.end).contains(&receipt.unit)
        || !assignment_tx_precedes_v2(duty.at.origin, receipt.response.origin)
    {
        return Err(different());
    }
    Ok(duty)
}

// One authenticated root for each kind. A later, wholly overlapping
// request still advances the union's material without buying another unit.
fn fold(orders: &mut [Duty], units: u64) -> io::Result<Option<SourceUnionRow>> {
    orders.sort_unstable_by_key(|d| (d.request.first, d.request.end));
    let Some(first) = orders.first() else { return Ok(None) };
    let mut union = SourceUnionRow {
        case: first.request.case,
        kind: first.request.kind,
        source: first.request.source,
        source_units: units,
        requested_units: 0,
        completed_units: 0,
        union: first.at,
    };
    let mut end = 0;
    let mut previous = None;
    for d in orders {
        let r = d.request;
        r.validate(units).map_err(|_| different())?;
        if previous.replace((r.first, r.end)) == Some((r.first, r.end))
            || r.source != union.source
            || r.kind != union.kind
            || r.case != union.case
            || d.completed > r.end - r.first
        {
            return Err(different());
        }
        if r.end > end {
            let fresh = r.end - end.max(r.first);
            union.requested_units = union.requested_units.checked_add(fresh).ok_or_else(different)?;
            end = r.end;
        }
        union.completed_units = union.completed_units.checked_add(d.completed).ok_or_else(different)?;
        if position(d.at) > position(union.union) {
            union.union = d.at;
        }
    }
    if union.completed_units > union.requested_units {
        return Err(different());
    }
    Ok(Some(union))
}

impl RetainedCaseFundingV2<'_> {
    fn units(&self, kind: SourceKind) -> io::Result<u64> {
        let inputs = TirSourceCatalogV2::input_units(self.original.class_prompt_form, self.original.job.declared_prefill_tokens);
        match kind {
            SourceKind::Input => Ok(inputs),
            SourceKind::ArtifactInventory => self.original.source.units.checked_sub(inputs).ok_or_else(different),
        }
    }

    pub(super) fn source(&mut self, kind: u8, body: &[u8], event: AcceptedMaterial) -> io::Result<()> {
        let m = self.original;
        let policy = &m.native_preimages.source_policy;
        self.source_bytes = self.source_bytes.checked_add(body.len() as u64).ok_or_else(different)?;
        if self.source_bytes > policy.max_history_bytes
            || body.len() as u64 > policy.max_native_body_bytes
            || event.origin.accepted_daa >= self.cutoff
        {
            return Err(different());
        }
        if kind == 3 {
            let (request, requester, signature) = signed_request_body_data(body).map_err(|_| different())?;
            let root = match request.kind {
                SourceKind::ArtifactInventory => m.registered.artifact,
                SourceKind::Input => Digest(m.job.prompt_token_ids_hash.as_bytes()),
            };
            request.validate(self.units(request.kind)?).map_err(|_| different())?;
            if request.case != self.binding.case
                || request.contract != self.contract
                || request.source != root
                || request.end - request.first > policy.max_units_per_request
                || self.duties.len() >= self.duties.capacity()
            {
                return Err(different());
            }
            let key = self.request_key(event.origin, requester)?;
            request::authenticate(&request, self.units(request.kind)?, requester, &key, signature)?;
            self.duties.push(Duty { at: event, request, completed: 0 });
            return Ok(());
        }

        // Unchanged retransmissions never append to the canonical journal.
        let (id, bytes) = response_body_data(self.binding.case, body).map_err(|_| different())?;
        let i = self.responses.binary_search_by_key(&event.digest, |r| r.receipt.response.digest).map_err(|_| different())?;
        let receipt = self.responses[i].receipt;
        if receipt.response != event || self.responses[i].seen || bytes.is_empty() || bytes.len() as u64 > m.source.max_unit_bytes {
            return Err(different());
        }
        let units = self.units(receipt.kind)?;
        let duty = find(&mut self.duties, id, &receipt)?;
        let result = &self.result;
        let size = bytes.len() as u64;
        let work = policy.work.source_preparation_read_work_v2(size).map_err(|_| unavailable())?;
        self.work = self.work.checked_sub(work).ok_or_else(unavailable)?;
        let heap = size.checked_mul(3).filter(|v| *v <= self.heap).ok_or_else(unavailable)?;
        let hold = reserve_native_pending_requests_v1(heap)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?
            .ok_or_else(unavailable)?;
        let (unit, opening) =
            StoredUnitV2::decode_opening(m.class_prompt_form, result.prefill, &duty.request, bytes).map_err(opening_error)?;
        hold.materialized_v1();
        if unit != receipt.unit
            || opening.sizes().ok() != Some((receipt.bytes, size))
            || !opening.authenticates(result, &duty.request, unit, units)
        {
            return Err(different());
        }
        let price = m.native_preimages.case_fees.source_unit_due(size).map_err(|_| different())?;
        self.responses[i].price(event, price, &mut self.unpriced)?;
        duty.completed = duty.completed.checked_add(1).ok_or_else(different)?;
        Ok(())
    }

    pub(super) fn check_unions(&mut self) -> io::Result<()> {
        if self.duties.len() != self.duties.capacity() {
            return Err(different());
        }
        let a = self.units(SourceKind::ArtifactInventory)?;
        let b = self.units(SourceKind::Input)?;
        self.duties.sort_unstable_by_key(|d| d.request.kind);
        let split = self.duties.partition_point(|d| d.request.kind == SourceKind::ArtifactInventory);
        let (artifact, input) = self.duties.split_at_mut(split);
        let unions = [fold(artifact, a)?, fold(input, b)?];
        let total = unions.iter().flatten().try_fold(0u64, |x, r| x.checked_add(r.requested_units)).ok_or_else(different)?;
        let (_, completed) =
            check_replayed_unions_v2(self.aux, &self.binding, self.last.ok_or_else(different)?, self.cutoff, total, |kind, source| {
                unions.iter().flatten().find(|r| r.kind == kind && r.source == source).copied()
            })
            .map_err(|_| different())?;
        if completed != self.responses.len() as u64 {
            return Err(different());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{event, receipt};
    use super::*;
    use crate::palw_positive_source_v2::history::request_body_data;

    fn order(at: u8, first: u64, end: u64, completed: u64) -> Duty {
        let r = receipt(9, None);
        Duty {
            at: event(at),
            request: SourceRequest {
                version: 2,
                revision: 1,
                case: r.case,
                contract: Digest([30; 64]),
                source: r.source,
                kind: r.kind,
                first,
                end,
            },
            completed,
        }
    }

    #[test]
    fn retained_opening_distinguishes_temporary_allocation_pressure_from_malformed_data() {
        assert_eq!(opening_error(PositiveSourceGeometryErrorV2::Budget).kind(), io::ErrorKind::WouldBlock);
        assert_eq!(opening_error(PositiveSourceGeometryErrorV2::Binding).kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn retained_response_needs_its_own_earlier_request_even_where_ranges_overlap() {
        let mut requests = [order(1, 0, 4, 0), order(2, 1, 3, 0)];
        let mut first = receipt(3, None);
        first.unit = 2;
        let a = requests[0].request.id();
        let b = requests[1].request.id();
        assert!(find(&mut requests, a, &first).is_ok());
        assert!(find(&mut requests, b, &first).is_err());
        first.duty = event(2);
        assert!(find(&mut requests, b, &first).is_ok());
        first.duty.origin.carrier_block.0[0] ^= 1;
        assert!(find(&mut requests, b, &first).is_err());
        first.duty = event(2);
        first.unit = 3;
        assert!(find(&mut requests, b, &first).is_err());
        first.unit = 1;
        first.response = event(1);
        assert!(find(&mut requests, b, &first).is_err());
        assert!(find(&mut [], b, &first).is_err());
    }

    #[test]
    fn retained_request_union_keeps_latest_overlap_gaps_and_pending_units() {
        let mut orders = [order(1, 6, 9, 1), order(2, 1, 4, 1), order(3, 0, 2, 1), order(4, 2, 3, 0)];
        let u = fold(&mut orders, 9).unwrap().unwrap();
        assert_eq!((u.requested_units, u.completed_units, u.union), (7, 3, event(4)));
        assert_eq!(fold(&mut [order(1, 0, u64::MAX, 0)], u64::MAX).unwrap().unwrap().requested_units, u64::MAX);
        assert!(fold(&mut [order(1, 1, 4, 1), order(2, 1, 4, 1)], 9).is_err());
        assert!(fold(&mut [order(1, 1, 4, 4)], 9).is_err());
        assert!(fold(&mut [order(1, 6, 10, 0)], 9).is_err());
        assert!(fold(&mut [], 9).unwrap().is_none());
    }

    #[test]
    fn retained_request_checks_the_literal_principal_range_and_signature() {
        use libcrux_ml_dsa::ml_dsa_87::portable;
        use misaka_palw_positive_contract::identity::{REQUEST_SIGN_CONTEXT, principal};
        let pair = portable::generate_key_pair([9; 32]);
        let key = pair.verification_key.as_ref();
        let who = principal(key);
        let r = order(1, 0, 4, 0).request;
        let sig = portable::sign(&pair.signing_key, &r.signing_id(who).0, REQUEST_SIGN_CONTEXT, [27; 32]).unwrap();
        let mut body = vec![2, 0, 1, 0, 3];
        body.extend(borsh::to_vec(&r).unwrap());
        body.extend(borsh::to_vec(&who).unwrap());
        body.extend_from_slice(sig.as_ref());
        let check = |body: &[u8]| {
            let (request, requester, signature) = signed_request_body_data(body).unwrap();
            request::authenticate(&request, 8, requester, key, signature)
        };
        check(&body).unwrap();
        let principal_offset = 5 + borsh::to_vec(&r).unwrap().len();
        for index in [principal_offset - 8, principal_offset, body.len() - 1] {
            body[index] ^= 1;
            assert!(check(&body).is_err());
            body[index] ^= 1;
        }
    }

    #[test]
    fn retained_source_body_keeps_the_request_id_and_excludes_signature_bytes_from_the_range() {
        use misaka_palw_positive_contract::identity::SIGNATURE_BYTES;
        let r = order(1, 0, 4, 0).request;
        let mut body = vec![2, 0, 1, 0, 3];
        body.extend(borsh::to_vec(&r).unwrap());
        body.extend([7; 64]);
        body.extend([8; SIGNATURE_BYTES]);
        assert_eq!(request_body_data(&body).unwrap(), r);
        assert!(request_body_data(&body[..body.len() - 1]).is_err());
        body[4] = 4;
        assert!(request_body_data(&body).is_err());
        let mut response = vec![2, 0, 1, 0, 4];
        response.extend(borsh::to_vec(&r.case).unwrap());
        response.extend(borsh::to_vec(&r.id()).unwrap());
        response.extend(borsh::to_vec(&vec![1u8, 2, 3]).unwrap());
        assert_eq!(response_body_data(r.case, &response).unwrap(), (r.id(), &[1u8, 2, 3][..]));
        response[5] ^= 1;
        assert!(response_body_data(r.case, &response).is_err());
    }
}
