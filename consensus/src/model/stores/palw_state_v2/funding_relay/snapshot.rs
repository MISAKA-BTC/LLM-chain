//! Reopen the original op14 archive in the same batch as the checked
//! pruning snapshot. There is no credit, binding or signature transition.
use super::*;
use kaspa_consensus_core::{
    api::relay_charges::RelayChargesV2,
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_positive_funding_relay_v2::funding_relay_carrier_matches_v2,
    palw_positive_rows_v2::restore::PositiveAuxRowsV2,
};
use misaka_palw_positive_contract::{
    assignment::{
        funding_relay::{FUNDING_RELAY_MAX_BODY_BYTES_V2, RelayFundingPurposeV2},
        funding_relay_rows::FundingRelayCustodyRowV2,
    },
    native::NativeRowKey,
    rows::{NativeHash64, NativeOutpoint},
};

fn authorizations(aux: &PositiveAuxRowsV2) -> impl Iterator<Item = (&[u8], &[u8])> {
    let funding = NativeOutpoint { transaction: NativeHash64([0; 64]), index: 0 };
    let start = NativeRowKey::FundingRelayAuthorization { funding, purpose: RelayFundingPurposeV2::PosterA }.encode();
    aux.range((KERNEL_AUX_TABLE, start.clone())..)
        .take_while(move |((table, k), _)| *table == KERNEL_AUX_TABLE && k.starts_with(&start[..5]))
        .map(|((_, k), v)| (k.as_slice(), v.as_slice()))
}

fn visit_pairs(
    aux: &PositiveAuxRowsV2,
    mut visit: impl FnMut(&FundingRelayAuthorizationRowV2, &FundingRelayCustodyRowV2) -> StoreResult<()>,
) -> StoreResult<()> {
    for (k, v) in authorizations(aux) {
        let NativeRowBody::FundingRelayAuthorization(auth) =
            NativeRowValue::decode(k, v).map_err(|_| invalid("snapshot authorization codec"))?.body
        else {
            return Err(invalid("snapshot authorization kind"));
        };
        let key = NativeRowKey::FundingRelayCustody { funding: auth.terms.funding_outpoint, purpose: auth.terms.funding_purpose };
        let NativeRowBody::FundingRelayCustody(custody) = retire::required(aux, key)? else {
            return Err(invalid("snapshot custody kind"));
        };
        custody.check_pair(&auth).map_err(|_| invalid("snapshot registration pair"))?;
        visit(&auth, &custody)?;
    }
    Ok(())
}

fn workspace() -> StoreResult<NativeDemandLeaseV1> {
    let bytes = 8 * size_of::<NativeRowValue>() + 3 * size_of::<FundingRelayRegistrationBodyV2>() + 16 * 1024;
    reserve_native_pending_requests_v1(bytes as u64)
        .map_err(|e| capacity(&e.to_string()))?
        .ok_or_else(|| capacity("snapshot relay workspace"))
}

fn partition(
    auth: &FundingRelayAuthorizationRowV2,
    offered: Option<&[u8]>,
    saved: Option<FundingRelayCarrierFeesV2>,
) -> StoreResult<FundingRelayCarrierFeesV2> {
    let Some(raw) = offered else {
        // A different donor can supply the missing original. Retrying
        // this peer after freeing local capacity cannot supply it.
        return saved.ok_or_else(|| {
            let id = auth.metadata_charge.digest;
            StoreError::KeyNotFound(DbKey::new(&key(id)[..2], id.0))
        });
    };
    let fees = FundingRelayCarrierFeesV2::from_archive_bytes(raw).map_err(|_| invalid("snapshot charge codec"))?;
    if auth.carrier_charge_material(fees).ok() != Some(auth.metadata_charge) || saved.is_some_and(|local| local != fees) {
        return Err(invalid("snapshot charge differs from selected registration"));
    }
    Ok(fees)
}

impl DbPalwStateV2Store {
    pub(crate) fn has_snapshot_relays_v2(aux: &PositiveAuxRowsV2) -> bool {
        authorizations(aux).next().is_some()
    }

    pub(crate) fn snapshot_relay_charges_v2(&self, aux: &PositiveAuxRowsV2) -> StoreResult<Option<RelayChargesV2>> {
        let n = authorizations(aux).count();
        if n == 0 {
            return Ok(None);
        }
        let _scratch = workspace()?;
        let mut page = RelayChargesV2::allocate(n).map_err(|e| capacity(&e.to_string()))?;
        let mut slots = page.slots();
        visit_pairs(aux, |auth, _| {
            let fees = self.read_funding_relay_charge_v2(auth)?.ok_or_else(|| capacity("donor missing original relay charge"))?;
            slots.next().ok_or_else(|| invalid("snapshot charge count"))?.copy_from_slice(&fees.archive_bytes());
            Ok(())
        })?;
        drop(slots);
        Ok(Some(page))
    }

    /// At process open a previous completed cut may have collected the
    /// duplicate while the next cut has not yet finished. No pruning worker
    /// can finish that move until after cold validation. Reconstitute the
    /// exact bytes, never interpret the advancing root as a completed cut.
    pub(crate) fn reopen_interrupted_relay_archive_v2(&mut self, aux: &PositiveAuxRowsV2) -> StoreResult<()> {
        let mut batch = WriteBatch::default();
        if let Some(_ticket) = self.stage_snapshot_relays_v2(&mut batch, Some(aux), None)? {
            if !kaspa_utils::storage_budget::global_writable() {
                return Err(capacity("interrupted relay archive awaits writable storage"));
            }
            self.db.write(batch)?;
        }
        Ok(())
    }

    /// Called under the archive write guard after the chain witness and
    /// restored native rows have been checked. Never overwrite existing data.
    pub(crate) fn stage_snapshot_relays_v2(
        &self,
        batch: &mut WriteBatch,
        aux: Option<&PositiveAuxRowsV2>,
        offered: Option<&RelayChargesV2>,
    ) -> StoreResult<Option<NativeStoreWriteTicketV1>> {
        let n = aux.map_or(0, |rows| authorizations(rows).count());
        let width = FUNDING_RELAY_CHARGE_BYTES_V2;
        if let Some(page) = offered
            && n.checked_mul(width) != Some(page.bytes().len())
        {
            return Err(invalid("snapshot charge count differs from authorizations"));
        }
        let Some(aux) = aux.filter(|_| n != 0) else { return Ok(None) };
        let mut lease = workspace()?;
        // Size and authenticate the entire set before any put. Use the same
        // selected order on both passes, not a list of peer-supplied DB keys.
        let scan = |mut output: Option<&mut WriteBatch>| {
            let mut fees = offered.map(|p| p.bytes().chunks_exact(width));
            let mut added = 0u64;
            visit_pairs(aux, |auth, custody| {
                let saved = self.read_funding_relay_charge_v2(auth)?;
                let incoming = fees.as_mut().map(|it| it.next().ok_or_else(|| invalid("missing fee slot"))).transpose()?;
                let charge = partition(auth, incoming, saved)?;
                let body = custody.registration_body(auth);
                let extent = FundingRelayStorageExtentV2::for_terms(&auth.terms).map_err(|_| invalid("snapshot relay extent"))?;
                let payload_key = key(auth.material.digest);
                let charge_key = key(auth.metadata_charge.digest);
                if payload_key == charge_key {
                    return Err(invalid("snapshot relay address collision"));
                }
                if let Some(raw) = self.db.get_pinned(payload_key)? {
                    if !funding_relay_carrier_matches_v2(&body, raw.as_ref()) {
                        return Err(invalid("snapshot relay conflicts with local carrier"));
                    }
                } else {
                    added = added.checked_add(extent.material_put_bytes).ok_or_else(|| capacity("snapshot relay batch"))?;
                    if let Some(batch) = output.as_deref_mut() {
                        let mut payload = [0u8; 3 + FUNDING_RELAY_MAX_BODY_BYTES_V2];
                        payload[..3].copy_from_slice(&[1, 0, 176]);
                        let mut rest = &mut payload[3..];
                        borsh::to_writer(&mut rest, &body).map_err(|_| invalid("snapshot op14 encoding"))?;
                        let written = FUNDING_RELAY_MAX_BODY_BYTES_V2 - rest.len();
                        if written as u64 != extent.body_bytes || written as u64 > auth.physical.max_frame_bytes {
                            return Err(invalid("snapshot relay frame size"));
                        }
                        batch.put(payload_key, &payload[..3 + written]);
                    }
                }
                if saved.is_none() {
                    added = added.checked_add(extent.charge_put_bytes).ok_or_else(|| capacity("snapshot charge batch"))?;
                    if let Some(batch) = output.as_deref_mut() {
                        batch.put(charge_key, charge.archive_bytes());
                    }
                }
                Ok(())
            })?;
            Ok::<_, StoreError>(added)
        };
        let added = scan(None)?;
        if added == 0 {
            return Ok(None);
        }
        let total = (batch.size_in_bytes() as u64).checked_add(added).ok_or_else(|| capacity("snapshot total batch"))?;
        self.ensure_relay_batch_room_v2(total)?;
        lease.grow_pending_memory_v1(total).map_err(|e| capacity(&e.to_string()))?;
        if scan(Some(batch))? != added || batch.size_in_bytes() as u64 != total {
            return Err(invalid("snapshot relay write changed after preflight"));
        }
        lease.materialized_v1();
        Ok(Some(NativeStoreWriteTicketV1 { _lease: Some(lease) }))
    }
}
