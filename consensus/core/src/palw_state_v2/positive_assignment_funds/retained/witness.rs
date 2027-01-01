//! Match each selected attempt to its original op1 bytes. The row walk
//! authenticates the panel key, signature and tenure at that position.
//! No later prover can supply a replacement record for an earlier attempt.
use super::*;
use crate::palw_positive_assignment_case_material_v2::assigned_witness_record_materials_v2;
use borsh::BorshDeserialize;
use misaka_palw_positive_contract::{
    identity::SIGNATURE_BYTES,
    messages::{MinerResultCommit, PanelWitnessCommit},
    record::ExecutionRecord,
};

pub(super) struct Openings {
    next: u32,
    expected: u32,
}

impl Openings {
    pub(super) fn new(expected: u32) -> Self {
        Self { next: 0, expected }
    }

    // The caller has already scanned the entire bounded native body.
    // Borrow the opaque record instead of decoding a second owned vector.
    pub(super) fn observe(
        &mut self,
        aux: &PositiveAuxRowsV2,
        result: &MinerResultCommit,
        origin: AcceptedOrigin,
        body: &[u8],
        max_record: u64,
        work: &mut u64,
    ) -> io::Result<(PanelWitnessCommit, [u8; PUBKEY_BYTES], AcceptedMaterial)> {
        if self.next >= self.expected {
            return Err(different());
        }
        // One extra pass over the body. Binding derives the Result ID
        // twice and the smaller Case ID once. Charge the selected row
        // separately below, before decoding it in the shared workspace.
        let charge = (body.len() as u64).checked_add(3 * size_of::<MinerResultCommit>() as u64).ok_or_else(unavailable)?;
        *work = work.checked_sub(charge).ok_or_else(unavailable)?;
        let mut bytes = body.strip_prefix(&[2, 0, 1, 0, 1]).ok_or_else(different)?;
        let witness = PanelWitnessCommit::deserialize_reader(&mut bytes).map_err(|_| different())?;
        let (signature, mut record) = bytes.split_at_checked(SIGNATURE_BYTES).ok_or_else(different)?;
        let size = u32::deserialize_reader(&mut record).map_err(|_| different())?;
        if size as usize != record.len() || witness.attempt != self.next {
            return Err(different());
        }
        let record = ExecutionRecord::decode(record, max_record, result.decode).map_err(|_| different())?;
        record.validate_binding(result, &witness).map_err(|_| different())?;
        let key = NativeRowKey::Witness(witness.id()).encode();
        let raw = aux.get(&(KERNEL_AUX_TABLE, key.clone())).ok_or_else(different)?;
        *work = work.checked_sub(raw.len() as u64).ok_or_else(unavailable)?;
        let NativeRowBody::Witness(selected) = NativeRowValue::decode(&key, raw).map_err(|_| different())?.body else {
            return Err(different());
        };
        let references =
            assigned_witness_record_materials_v2(&record.header(), record.generated_bytes(), witness.result, result.decode, origin)
                .map_err(|_| different())?;
        if selected.origin != origin
            || selected.witness != witness
            || selected.panel_signature.as_slice() != signature
            || [selected.record_header, selected.generated_tokens] != references
        {
            return Err(different());
        }
        self.next = self.next.checked_add(1).ok_or_else(different)?;
        Ok((witness, selected.panel_key, selected.role_assignment))
    }

    pub(super) fn finish(&self) -> io::Result<()> {
        if self.next == self.expected { Ok(()) } else { Err(different()) }
    }
}

#[cfg(test)]
mod tests;
