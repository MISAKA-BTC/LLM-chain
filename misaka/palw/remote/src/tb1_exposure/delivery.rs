//! Transport a single holder's signed release in the same TB1REL01 encoding
//! as the native batch. The enclosing transport provides the packet boundary.
use super::{Tb1ExposureJournal, Tb1HolderFreeze, invalid};
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_tb1::{
        Tb1Field,
        qualification::Tb1Qualification,
        release_batch_carrier::{PublishedRelease, RetainedRelease, decode_release_batch, encode_release_batch},
        releases::{Tb1HolderRelease, Tb1ReleaseContext},
        signatures::RELEASE_CONTEXT,
    },
};
use libcrux_ml_dsa::ml_dsa_65::{self, MLDSA65KeyPair};
use std::io;

impl Tb1ExposureJournal {
    pub fn sign_release_packet(
        &mut self,
        native: &dyn ConsensusApi,
        freeze: Tb1HolderFreeze,
        qualified: &Tb1Qualification<'_>,
        shares: &[(usize, Tb1Field)],
        message_limit: usize,
        key: &MLDSA65KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<Vec<u8>> {
        let context = Tb1ReleaseContext { round_ref: qualified.round_ref(), qual_root: qualified.root(), freeze_id: freeze.freeze_id };
        let row = Tb1HolderRelease { context, holder_slot: self.slot as usize, shares };
        let signature = self.sign_release(native, freeze, qualified, &row, message_limit, key, randomness)?;
        encode_release_batch(&[PublishedRelease { row, signature: &signature }], 1, message_limit)
            .map_err(|_| invalid("could not encode signed TB1 holder release"))
    }
}

impl Tb1HolderFreeze {
    /// Authenticate the packet against the publisher's independently resolved
    /// close and roster before including it in a batch. The native reader
    /// still verifies the batch position, certificate and support.
    pub fn authenticate_release_packet<'a>(
        self,
        packet: &'a [u8],
        qualified: &Tb1Qualification<'_>,
        message_limit: usize,
    ) -> io::Result<RetainedRelease<'a>> {
        let mut records = decode_release_batch(packet, 1, message_limit).map_err(|_| invalid("invalid TB1 holder packet"))?;
        let record = records.pop().ok_or_else(|| invalid("empty TB1 holder packet"))?;
        let signed = record.view();
        if signed.row.context.freeze_id != self.freeze_id || qualified.root() != self.qual_root {
            return Err(invalid("TB1 holder packet differs from published freeze"));
        }
        let key = qualified.roster().holder_keys.get(signed.row.holder_slot).ok_or_else(|| invalid("TB1 holder outside roster"))?;
        let message =
            qualified.holder_release_message(&signed.row, key, message_limit).map_err(super::Tb1CustodyError::InvalidRelease)?;
        ml_dsa_65::verify(key, &message, RELEASE_CONTEXT, signed.signature)
            .map_err(|_| invalid("invalid TB1 holder packet signature"))?;
        Ok(record)
    }
}

/// The lifecycle transaction payload and coinbase commitment for the same
/// ordered releases. Both are derived from the authenticated packet bytes.
pub struct HolderBatch {
    pub payload: Vec<u8>,
    pub commitment: [u8; 64],
}

impl Tb1HolderFreeze {
    pub fn prepare_holder_batch(
        self,
        packets: &[Vec<u8>],
        qualified: &Tb1Qualification<'_>,
        limits: super::publication::PublicationLimits,
    ) -> io::Result<HolderBatch> {
        use super::publication::{batch_commitment, release_batch_payload};
        if packets.is_empty() || packets.len() > limits.records {
            return Err(invalid("TB1 release batch size"));
        }
        let releases = packets
            .iter()
            .map(|bytes| self.authenticate_release_packet(bytes, qualified, limits.message_bytes))
            .collect::<io::Result<Vec<_>>>()?;
        let rows: Vec<_> = releases.iter().map(RetainedRelease::view).collect();
        Ok(HolderBatch { payload: release_batch_payload(&rows, limits)?, commitment: batch_commitment(&rows, limits)? })
    }
}
