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
use libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair;
use std::io;

impl Tb1ExposureJournal {
    /// The caller identifies the close. Only the holder's local consensus
    /// supplies the roster, schedule, freeze and native message bound.
    pub fn sign_selected_release_packet(
        &mut self,
        native: &dyn ConsensusApi,
        close: kaspa_consensus_core::Hash64,
        purpose: kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose,
        shares: &[(usize, Tb1Field)],
        key: &MLDSA87KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<Vec<u8>> {
        self.observe_branch(native)?;
        let epoch = super::stable_import_epoch(native)?;
        let tip = native.get_sink();
        let round = native.palw_tb1_holder_freeze(tip, close, purpose)?;
        self.sign_resolved_release_packet(native, tip, epoch, close, &round, shares, key, randomness)
    }

    pub(super) fn sign_resolved_release_packet(
        &mut self,
        native: &dyn ConsensusApi,
        tip: kaspa_consensus_core::Hash64,
        epoch: u64,
        close: kaspa_consensus_core::Hash64,
        round: &kaspa_consensus_core::palw_tb1::publication::SelectedHolderFreeze,
        shares: &[(usize, Tb1Field)],
        key: &MLDSA87KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<Vec<u8>> {
        let qualified = round.prepared.bootstrap()?;
        let freeze = Tb1HolderFreeze::from_selected(native, close, round)?;
        if native.get_sink() != tip || super::stable_import_epoch(native)? != epoch {
            return Err(super::Tb1CustodyError::ViewChanged { tip }.into());
        }
        let packet = self.sign_release_packet(native, freeze, &qualified, shares, round.message_limit, key, randomness)?;
        if super::stable_import_epoch(native)? != epoch {
            return Err(super::Tb1CustodyError::ViewChanged { tip }.into());
        }
        Ok(packet)
    }

    pub fn sign_release_packet(
        &mut self,
        native: &dyn ConsensusApi,
        freeze: Tb1HolderFreeze,
        qualified: &Tb1Qualification<'_>,
        shares: &[(usize, Tb1Field)],
        message_limit: usize,
        key: &MLDSA87KeyPair,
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
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(key, &message, RELEASE_CONTEXT, signed.signature)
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
        if packets.is_empty() || packets.len() > limits.records {
            return Err(invalid("TB1 release batch size"));
        }
        let releases = packets
            .iter()
            .map(|bytes| self.authenticate_release_packet(bytes, qualified, limits.message_bytes))
            .collect::<io::Result<Vec<_>>>()?;
        let rows: Vec<_> = releases.iter().map(RetainedRelease::view).collect();
        HolderBatch::encode(&rows, limits)
    }
}

impl HolderBatch {
    fn encode(rows: &[PublishedRelease<'_>], limits: super::publication::PublicationLimits) -> io::Result<Self> {
        use super::publication::{batch_commitment, release_batch_payload};
        Ok(Self { payload: release_batch_payload(rows, limits)?, commitment: batch_commitment(rows, limits)? })
    }

    /// Slot-ordered public outboxes may be offline or contain stale releases.
    /// Resolve and authenticate locally, then recheck the quorum on the live tip.
    pub fn from_selected_outboxes(
        native: &dyn ConsensusApi,
        close: kaspa_consensus_core::Hash64,
        purpose: kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose,
        directories: &[std::path::PathBuf; 4],
    ) -> io::Result<Option<Self>> {
        let tip = native.get_sink();
        let selected = native.palw_tb1_holder_freeze(tip, close, purpose)?;
        let q = selected.prepared.bootstrap()?;
        let roster = q.roster();
        if roster.coordinates.len() != directories.len() {
            return Err(invalid("TB1 publisher outboxes differ from native roster size"));
        }
        let freeze = Tb1HolderFreeze::from_selected(native, close, &selected)?;
        let round_ref = q.round_ref().try_into().map_err(|_| invalid("invalid TB1 round identifier"))?;
        let mut packets = Vec::new();
        for (slot, dir) in directories.iter().enumerate() {
            let Ok(packet) =
                super::worker::ReleaseOutbox::open(dir).and_then(|outbox| outbox.read(round_ref, slot as u32, selected.message_limit))
            else {
                continue;
            };
            if freeze.authenticate_release_packet(&packet, &q, selected.message_limit).is_ok_and(|r| r.view().row.holder_slot == slot)
            {
                packets.push(packet);
            }
        }
        if packets.len() < directories.len() - roster.f {
            return Ok(None);
        }
        Self::from_selected_packets(native, close, purpose, &packets).map(Some)
    }

    /// Assemble a quorum from independently arriving packets. Resolve the
    /// accepted close and message budget on the publisher's own node.
    pub fn from_selected_packets(
        native: &dyn ConsensusApi,
        close: kaspa_consensus_core::Hash64,
        purpose: kaspa_consensus_core::palw_tb1::freeze::Tb1MiningPurpose,
        packets: &[Vec<u8>],
    ) -> io::Result<Self> {
        use super::{AnchorState, Tb1CustodyError, publication::PublicationLimits};
        let epoch = super::stable_import_epoch(native)?;
        let tip = native.get_sink();
        let selected = native.palw_tb1_holder_freeze(tip, close, purpose)?;
        let q = selected.prepared.bootstrap()?;
        let roster = q.roster();
        if !(roster.coordinates.len() - roster.f..=roster.coordinates.len()).contains(&packets.len()) {
            return Err(invalid("TB1 publication requires a holder quorum"));
        }
        let freeze = Tb1HolderFreeze::from_selected(native, close, &selected)?;
        let limits = PublicationLimits::for_native_batch(selected.message_limit, &q)?;
        let mut records =
            packets.iter().map(|p| freeze.authenticate_release_packet(p, &q, limits.message_bytes)).collect::<io::Result<Vec<_>>>()?;
        records.sort_unstable_by_key(|r| r.view().row.holder_slot);
        let rows: Vec<_> = records.iter().map(RetainedRelease::view).collect();
        if rows.windows(2).any(|p| p[0].row.holder_slot == p[1].row.holder_slot) {
            return Err(invalid("duplicate TB1 holder in publication quorum"));
        }
        let batch = Self::encode(&rows, limits)?;
        if batch.payload.len() > selected.message_limit {
            return Err(invalid("TB1 quorum carrier exceeds native byte budget"));
        }
        let (state, daa, generation) = super::custody_anchor_state(native, close, epoch)?;
        if generation != tip {
            return Err(Tb1CustodyError::ViewChanged { tip }.into());
        }
        freeze.check_window(daa)?;
        match state {
            AnchorState::Finalized => (),
            AnchorState::Detached => return Err(Tb1CustodyError::DifferentBranch.into()),
            AnchorState::Pending => return Err(Tb1CustodyError::NotFinalized.into()),
        }
        Ok(batch)
    }
}
