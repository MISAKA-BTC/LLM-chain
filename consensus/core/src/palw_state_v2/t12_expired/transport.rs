//! Cost and identity checks on a complete *local* set. These prefixes are
//! sizing fixtures only. Nothing here admits or signs a transaction.
use super::{Parts, invalid, profile, proposal::PACKET};
use crate::{
    Hash64,
    config::params::Params,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_state_v2::PalwBlockContextV2,
    palw_tb1::{common_rebootstrap::BODY_LEN, winner_capacity::funded_control_envelope},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use std::io;

pub(super) const PART: &[u8; 8] = b"T12XKP01";
pub(super) const CLOSE: &[u8; 8] = b"T12XKC01";
pub(super) const DRAFT: usize = 2 * 64 + 2 * 8 + BODY_LEN + 4 * 64;

#[derive(Clone, Copy)]
pub struct FeeInput {
    pub point: TransactionOutpoint,
    pub payer: Hash64,
    pub cap: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cost {
    pub payload: u64,
    pub compute: u64,
    pub transient: u64,
    pub storage: u64,
    pub fee: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Transport {
    // Pinned unsigned IDs commit to the packet, named input and change.
    // Signature bytes and contextual mass must still be checked separately.
    pub(super) ids: [Hash64; 5],
    pub parent: PalwBlockContextV2,
    pub reference: [Hash64; 5],
    pub costs: [Cost; 5],
    pub total_fee: u64,
}

impl Parts<'_> {
    // The canonical signed packet already contains its seat and contract.
    // The close must also carry the exact terms, not just their digest.
    pub(super) fn frames(&self) -> io::Result<[Vec<u8>; 5]> {
        let packets = self.packets()?;
        let mut frames: [Vec<u8>; 5] = Default::default();
        for (frame, packet) in frames.iter_mut().zip(packets) {
            if packet.len() != PACKET {
                return Err(invalid());
            }
            *frame = [PART.as_slice(), packet].concat();
        }
        frames[4] = self.close_frame()?;
        Ok(frames)
    }

    pub(super) fn close_frame(&self) -> io::Result<Vec<u8>> {
        let draft = borsh::to_vec(self.draft)?;
        let refs = borsh::to_vec(&self.reference()?)?;
        if draft.len() != DRAFT || refs.len() != 320 {
            return Err(invalid());
        }
        Ok([CLOSE.as_slice(), &draft, &refs].concat())
    }

    /// Caller supplies eligible, unreserved UTXOs from one selected view and
    /// the ordinary payer's fee quote. No new fee policy in consensus. Check
    /// each indivisible carrier separately against the static ceiling. Actual
    /// admission must still subtract busy slots and check live reservations.
    pub fn preview_transport(
        &self,
        params: &Params,
        mut current: impl FnMut() -> Option<PalwBlockContextV2>,
        funding: [FeeInput; 5],
        total_cap: u64,
        mut available: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
        mut quote: impl FnMut(u64) -> Option<u64>,
    ) -> io::Result<Transport> {
        let parent = self.parent.ok_or_else(invalid)?;
        if !profile(params) || current() != Some(parent) {
            return Err(invalid());
        }
        for (i, f) in funding.iter().enumerate() {
            if f.point.transaction_id == Hash64::default()
                || f.payer == Hash64::default()
                || funding[..i].iter().any(|x| x.point == f.point)
                || self.draft.terms.seats.iter().any(|s| s.bond.0 == f.point)
            {
                return Err(invalid());
            }
        }
        let stage = params.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?;
        let mut room = stage.partition;
        if let Some(policy) = params.palw_winner_schedule_policy() {
            room = room.subtract(policy.schedule_partition).ok_or_else(invalid)?;
        }
        let native = NativeCarriageMassParamsV22::from_consensus_params(params);
        let mut costs = Vec::with_capacity(5);
        let mut total_fee = 0u64;
        let mut ids = [Hash64::default(); 5];
        for (payload, f) in self.frames()?.into_iter().zip(funding) {
            let entry = available(&f.point).ok_or_else(invalid)?;
            let spk = p2pkh_mldsa87_spk(f.payer.as_byte_slice());
            // Use the selected parent, never the proposed future service date.
            // Do not assume accelerated settlement or pending child change.
            if entry.script_public_key != spk
                || entry.block_daa_score > parent.daa_score
                || (entry.is_coinbase
                    && !crate::dns_finality::coinbase_spend_settled(
                        entry.block_daa_score,
                        parent.daa_score,
                        params.coinbase_spend_maturity(),
                        None,
                    ))
            {
                return Err(invalid());
            }
            let len = payload.len() as u64;
            let env = NativeCarrierEnvelopeV22 { max_payload_bytes: len, ..funded_control_envelope() };
            let mass = native.non_contextual_envelope(&env).map_err(io::Error::other)?;
            super::enrollment::capacity::preview(stage, room, mass.compute_mass, mass.transient_mass, payload.len())?;
            let fee = quote(mass.compute_mass).ok_or_else(invalid)?;
            total_fee = total_fee.checked_add(fee).ok_or_else(invalid)?;
            if fee == 0 || fee > f.cap || total_fee > total_cap || fee >= entry.amount {
                return Err(invalid());
            }
            let input = TransactionInput::new(f.point, vec![0; env.max_signature_script_bytes as usize], MAX_TX_IN_SEQUENCE_NUM, 1);
            let output = TransactionOutput::new(entry.amount - fee, spk);
            let tx = Transaction::new(TX_VERSION, vec![input], vec![output], 0, SUBNETWORK_ID_PALW_LIFECYCLE.clone(), 0, payload);
            ids[costs.len()] = tx.id();
            let populated = PopulatedTransaction::new(&tx, vec![entry]);
            let storage = crate::mass::MassCalculator::new_with_consensus_params(params)
                .calc_contextual_masses(&populated)
                .ok_or_else(invalid)?
                .storage_mass;
            let full = NativeCarrierEnvelopeV22 { max_storage_mass: mass.max(), ..env };
            native.check_transaction(&full, &populated).map_err(io::Error::other)?;
            costs.push(Cost { payload: len, compute: mass.compute_mass, transient: mass.transient_mass, storage, fee });
        }
        if current() != Some(parent) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(Transport { ids, parent, reference: self.reference()?, costs: costs.try_into().map_err(|_| invalid())?, total_fee })
    }
}
