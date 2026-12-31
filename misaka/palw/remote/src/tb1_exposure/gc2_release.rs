//! GC2's native freeze handoff to the existing durable holder exposure journal.

use super::{Tb1CustodyError, Tb1ExposureJournal, Tb1HolderFreeze};
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_tb1::{publication::gc2::GateCPublication, releases::Tb1HolderRelease},
};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87KeyPair, MLDSA87Signature};
use std::io;

mod exposure;

impl Tb1ExposureJournal {
    /// Sign within the original native GC2 publication capability. This
    /// prospective assignment lock does not imply legacy branch finality.
    pub fn sign_gate_c_release(
        &mut self,
        native: &dyn ConsensusApi,
        publication: &GateCPublication<'_>,
        row: &Tb1HolderRelease<'_>,
        byte_limit: usize,
        key: &MLDSA87KeyPair,
        randomness: [u8; 32],
    ) -> io::Result<MLDSA87Signature> {
        exposure::sign(self, native, publication, row, byte_limit, key, randomness)
    }

    /// Keep observing an exposed close even when no new signing is allowed.
    pub fn observe_gate_c_branch(
        &mut self,
        native: &dyn ConsensusApi,
        profile: kaspa_consensus_core::Hash64,
        round: &[u8],
    ) -> io::Result<()> {
        exposure::observe(self, native, profile, round)
    }

    /// GC2 Ready uses the existing wire and encrypted share journal after
    /// the dedicated native DAA reader has authenticated its public end.
    #[allow(clippy::too_many_arguments)]
    pub fn publish_gate_c_ready(
        &mut self,
        native: &dyn ConsensusApi,
        tip: kaspa_consensus_core::Hash64,
        epoch: u64,
        holder: &kaspa_consensus_core::palw_tb1::vss_holder::VssHolder<'_>,
        history: &kaspa_consensus_core::palw_tb1::vss_public::gc2::Gc2VssHistory,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        outbox: &super::worker::ReleaseOutbox,
    ) -> io::Result<Option<Vec<u8>>> {
        use kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1;
        use kaspa_consensus_core::palw_tb1::{qualification::Tb1Ready, ready_carrier, signatures};
        let current = || -> io::Result<()> {
            if native.get_sink() != tip || super::stable_import_epoch(native)? != epoch {
                return Err(Tb1CustodyError::ViewChanged { tip }.into());
            }
            Ok(())
        };
        current()?;
        self.observe_branch(native)?;
        let round = history.round_ref();
        if history.parent() != tip
            || self.key.as_slice() != key.verification_key.as_slice()
            || self.id != super::binding(&round, &self.key)?
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "GC2 Ready journal differs from selected custody"));
        }
        let ready = holder.gc2_ready(history).map_err(|why| match why {
            NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why.to_string()),
            NativeDecodeErrorV1::Decode(why) => why,
        })?;
        let Some((share, row)) = ready else { return Ok(None) };
        if row.holder_slot != self.slot as usize {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "GC2 Ready holder differs"));
        }
        let dealer = row.dealer_slot as u32;
        let read_original = || -> io::Result<Option<Vec<u8>>> {
            match outbox.read_ready(&round, self.slot, dealer, ready_carrier::READY_PACKET_BYTES) {
                Ok(packet) => {
                    let original = ready_carrier::verify_ready_packet(&packet, &round, self.slot, dealer, &self.key)
                        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid original GC2 Ready outbox"))?;
                    if original.end != row.end || self.recover_ready_share(&original, storage)? != share {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "GC2 Ready differs from original retained share"));
                    }
                    Ok(Some(packet))
                }
                Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(why) => Err(why),
            }
        };
        if let Some(packet) = read_original()? {
            current()?;
            return Ok(Some(packet));
        }
        self.retain_ready_share(share, &row, storage)?;
        current()?;
        let message = signatures::ready_message(&row, ready_carrier::READY_MESSAGE_BYTES)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid GC2 Ready message"))?;
        let signature = libcrux_ml_dsa::ml_dsa_87::sign(&key.signing_key, &message, signatures::READY_CONTEXT, [0; 32])
            .map_err(|_| io::Error::other("GC2 Ready signing failed"))?;
        let packet = ready_carrier::encode_ready(&Tb1Ready { signature: signature.as_slice(), ..row })
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid GC2 Ready packet"))?;
        outbox.publish_ready(&round, self.slot, dealer, &self.key, &packet)?;
        current()?;
        read_original()
    }
}

fn check_observation(native: &dyn ConsensusApi, publication: &GateCPublication<'_>) -> Result<(), Tb1CustodyError> {
    let tip = native.get_sink();
    let selected = native.is_chain_ancestor_of(publication.observation_block(), tip).map_err(Tb1CustodyError::NativeRead)?;
    if native.get_sink() != tip {
        return Err(Tb1CustodyError::ViewChanged { tip });
    }
    if !selected {
        return Err(Tb1CustodyError::DifferentBranch);
    }
    Ok(())
}
