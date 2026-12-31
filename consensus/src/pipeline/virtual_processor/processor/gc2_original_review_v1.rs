//! Read-only signed-packet preflight. This is neither mempool admission nor
//! certification: ordinary submission and accepted-block validation still run.
use super::*;
use kaspa_consensus_core::{
    hashing::tx::hash,
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
    palw_native_resource_v1::{
        NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1, btree_node_envelope_bytes_v1, preflight_native_value_v1,
        reserve_native_pending_requests_v1,
    },
    palw_tb1::qf1_original_carrier::{
        self, Qf1OriginalCarrier,
        template_packet::{OriginalTemplateRole, local_original_template_role},
    },
    tx::{ScriptPublicKey, TransactionInput, TransactionOutpoint, TransactionOutput},
};
use std::{
    collections::BTreeSet,
    io::{self, Read},
};

fn invalid(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.to_string())
}
fn pending(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why.to_string())
}

// Shape-only transparent wrappers preserve the actual decoded element sizes.
// The exact Borsh scan runs before any nested Vec allocation.
#[repr(transparent)]
struct InputShape(TransactionInput);
#[repr(transparent)]
struct OutputShape(TransactionOutput);
#[repr(transparent)]
struct TransactionShape(Transaction);
#[repr(transparent)]
struct PacketShape(Vec<Transaction>);
impl NativeWireScanV1 for InputShape {
    fn scan_native_wire_v1<R: Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        <(TransactionOutpoint, Vec<u8>, u64, u8)>::scan_native_wire_v1(r)
    }
}
impl NativeWireScanV1 for OutputShape {
    fn scan_native_wire_v1<R: Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        <(u64, ScriptPublicKey)>::scan_native_wire_v1(r)
    }
}
impl NativeWireScanV1 for TransactionShape {
    fn scan_native_wire_v1<R: Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        r.step()?;
        let mut sum = <(u16, Vec<InputShape>, Vec<OutputShape>, u64)>::scan_native_wire_v1(r)?;
        // subnetwork, gas, payload, storage-mass commitment, cached ID.
        sum = sum
            .merge(<([u8; kaspa_consensus_core::subnets::SUBNETWORK_ID_SIZE], u64, Vec<u8>, u64, Hash64)>::scan_native_wire_v1(r)?)?;
        Ok(sum)
    }
}
impl NativeWireScanV1 for PacketShape {
    fn scan_native_wire_v1<R: Read>(r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        Vec::<TransactionShape>::scan_native_wire_v1(r)
    }
}

fn packet_shape(bytes: &[u8]) -> io::Result<u64> {
    if bytes.get(..4) != Some(4u32.to_le_bytes().as_slice()) {
        return Err(invalid("GC2 Original review requires exactly four transactions"));
    }
    Ok(preflight_native_value_v1::<PacketShape>(bytes, bytes.len() as u64)?.logical_requests_v1())
}

impl VirtualStateProcessor {
    /// Native verification of the exact saved Original4, pinned to the current
    /// semantic parent and template clock. The returned hashes are observations,
    /// never a transferable VerifiedOriginalPacket or an acceptance capability.
    pub(crate) fn gc2_original_review_v1(
        &self,
        tip: BlockHash,
        blue: u64,
        daa: u64,
        bytes: &[u8],
    ) -> io::Result<(u64, Hash64, Hash64, [Hash64; 4])> {
        let params = &self.native_redemption_params_v33;
        // Native Mass prices every variable byte; permit only the fixed Borsh
        // count/cache overhead in addition to one block's existing Mass bound.
        let wire_limit =
            params.max_block_mass.checked_add(4 * (64 + 8 + 16) + 4).ok_or_else(|| invalid("Original review byte bound overflow"))?;
        if bytes.len() as u64 > wire_limit {
            return Err(invalid("Original review exceeds one bounded packet"));
        }
        let packet_owner = reserve_native_pending_requests_v1(packet_shape(bytes)?).map_err(pending)?;
        let mut txs: Vec<Transaction> = borsh::from_slice(bytes).map_err(invalid)?;
        if let Some(owner) = &packet_owner {
            owner.materialized_v1();
        }
        // A serialized cached ID is not authoritative.
        for tx in &mut txs {
            tx.finalize();
        }
        let mut roles = [false; 4];
        for tx in &txs {
            let role = match local_original_template_role(tx) {
                Some(OriginalTemplateRole::Original) => 0,
                Some(OriginalTemplateRole::Reference) => 1,
                Some(OriginalTemplateRole::Producer) => 2,
                Some(OriginalTemplateRole::Supplier) => 3,
                _ => return Err(invalid("Original4 contains an unrelated carrier")),
            };
            if std::mem::replace(&mut roles[role], true) {
                return Err(invalid("Original4 repeats a carrier role"));
            }
        }

        let virtual_before = self.virtual_stores.read().state.get().map_err(pending)?;
        if virtual_before.daa_score != daa || virtual_before.ghostdag_data.blue_score != blue {
            return Err(pending("candidate clock changed before Original review"));
        }
        let selected = self.gc2_template_security_parent(&virtual_before).map_err(pending)?;
        if selected != tip {
            return Err(pending("selected GC2 parent changed before Original review"));
        }
        // All historical loading and accepted-link restoration precede the
        // virtual read guard, matching template lock ordering.
        let parent = self.palw_template_parent_checked_v1(tip).map_err(|e| pending(format!("GC2 parent unavailable: {e:?}")))?;
        if parent.last_point().is_none_or(|point| point.block != tip) {
            return Err(pending("GC2 parent state point differs"));
        }
        let reference = Moe2AwardSource::from_transactions(&txs).map_err(|e| invalid(e.reason()))?.reference;
        let close = self.qf1_source_block_at(&parent, reference.close).map_err(pending)?;
        let original = txs
            .iter()
            .find(|tx| local_original_template_role(tx) == Some(OriginalTemplateRole::Original))
            .ok_or_else(|| invalid("missing Original"))?;
        let original = Qf1OriginalCarrier::decode(&original.payload).map_err(|_| invalid("invalid Original"))?;
        let verified = self.gc2_original_packet_v1(&parent, tip, &close, reference, &original).map_err(|error| match error {
            super::gc2_original_input_v1::Gc2OriginalInputFaultV1::Invalid(why) => invalid(why),
            super::gc2_original_input_v1::Gc2OriginalInputFaultV1::Pending(why) => pending(why),
        })?;
        let attempt = original.gc2.as_ref().ok_or_else(|| invalid("missing GC2 annex"))?.binding.attempt;
        let contract = qf1_original_carrier::check_original_submission_gc2(params, &parent, &close, &txs, blue, daa, &verified)
            .map_err(invalid)?
            .ok_or_else(|| invalid("Original4 requires its funded supplier contract"))?;

        let input_count = txs
            .iter()
            .try_fold(0u64, |sum, tx| sum.checked_add(tx.inputs.len() as u64))
            .ok_or_else(|| invalid("Original input count overflow"))?;
        let seen_bytes = input_count
            .checked_mul(btree_node_envelope_bytes_v1::<(Hash64, u32), ()>() as u64)
            .ok_or_else(|| invalid("Original input workspace overflow"))?;
        let seen_owner = reserve_native_pending_requests_v1(seen_bytes).map_err(pending)?;
        let mut spent = BTreeSet::new();
        let mut mass = [0u64; 3];
        for tx in &txs {
            self.transaction_validator.validate_tx_in_isolation(tx).map_err(invalid)?;
            for input in &tx.inputs {
                let point = input.previous_outpoint;
                if !spent.insert((point.transaction_id, point.index))
                    || parent.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()
                    || parent.qf1_supplier_input_reserved(point)
                {
                    return Err(invalid("Original fees overlap, spend a Bond or consume a reserved supplier input"));
                }
                if let Some(owner) = &seen_owner {
                    owner.materialized_v1();
                }
            }
            let measured = self.transaction_validator.mass_calculator.calc_non_contextual_masses(tx);
            for (total, value) in mass.iter_mut().zip([measured.compute_mass, measured.transient_mass, tx.mass()]) {
                *total = total.checked_add(value).ok_or_else(|| invalid("Original group Mass overflow"))?;
                if *total > params.max_block_mass {
                    return Err(invalid("Original group exceeds native Mass"));
                }
            }
        }
        let guard = self.virtual_stores.read();
        let current = guard.state.get().map_err(pending)?;
        if !Arc::ptr_eq(&current, &virtual_before) {
            return Err(pending("selected view changed during Original review"));
        }
        let registry = self.native_registry(daa, Some(&parent)).map_err(pending)?;
        // Exact native signature/value/storage-Mass checks against this captured
        // UTXO view. No mempool entry is removed or reserved by this review.
        for tx in &txs {
            self.transaction_validator
                .validate_tx_in_header_context_with_args(tx, daa, virtual_before.past_median_time)
                .map_err(invalid)?;
            self.validate_native_input_context(tx, &guard.utxo_set, daa, registry, TxValidationFlags::Full, None).map_err(invalid)?;
        }
        let (terms, funding, local) = contract;
        if !funding.covers_registration(params, &parent, terms, local, |point| guard.utxo_set.get(point)) {
            return Err(invalid("supplier response funding no longer covers the signed contract"));
        }
        let tip_daa = self.headers_store.get_header(tip).map_err(pending)?.daa_score;
        let hashes = std::array::from_fn(|i| hash(&txs[i]));
        Ok((tip_daa, reference.claim, attempt, hashes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::{TransactionInput, TransactionOutput};

    #[test]
    fn review_preflight_scans_actual_transaction_allocations_before_decode() {
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(7), 0), vec![2; 37], 0, 1);
        let tx = Transaction::new(
            0,
            vec![input],
            vec![TransactionOutput::new(17, ScriptPublicKey::default())],
            0,
            kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![3; 91],
        );
        let txs = vec![tx; 4];
        let bytes = borsh::to_vec(&txs).unwrap();
        assert!(packet_shape(&bytes).unwrap() >= 4 * std::mem::size_of::<Transaction>() as u64);
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(packet_shape(&trailing).is_err());
        for end in [0, 3, 4, bytes.len() - 1] {
            assert!(packet_shape(&bytes[..end]).is_err());
        }
        let mut count = bytes.clone();
        count[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(packet_shape(&count).is_err());
        // First transaction input Vec starts after outer count and tx version.
        let mut nested = bytes;
        nested[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(packet_shape(&nested).is_err());
    }
}
