//! Borrow header signing fields before decoding the owning envelopes. The
//! original header validators still enforce every algorithm and lane fence.
use super::{Block, Declaration, Scheme, Usage, invalid};
use crate::{
    Hash64,
    header::Header,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN as KEY, MLDSA87_SIGNATURE_LEN as SIG},
    palw_attempt_material_v3::{PALW_ATTEMPT_MATERIAL_WIRE_MAGIC_V3, PALW_MATERIAL_MAX_PROVIDERS_V3},
    palw_attempt_v2::PALW_ATTEMPT_V2_WIRE_MAGIC,
    palw_exec_v2::{PALW_EXEC_V2_CARRIAGE_MAGIC, PalwExecSubtypeV2, PalwExecTxPermitV2, PalwWorkSliceV1},
    palw_execution_lane_v1::PALW_EXEC_CARRIAGE_MAGIC_V1,
    palw_freeprompt_v3::PALW_FP_V3_SPEND_CARRIAGE_MAGIC,
    palw_material_capacity_v1::PalwMaterialScopeV1,
    palw_native_receipt_v39::PALW_NATIVE_RECEIPT_CARRIAGE_MAGIC_V39,
    palw_receipt_v4::{PALW_RECEIPT_V4_CARRIAGE_MAGIC, PalwRedemptionAuthV4},
    pow_layer0::{POW_ALGO_ID_PALW_RECEIPT_V3, POW_ALGO_ID_PALW_ROUND_V1, is_palw_attempt_algo_id},
};
use borsh::BorshDeserialize;
use std::io;

fn skip(bytes: &mut &[u8], n: usize) -> io::Result<()> {
    *bytes = bytes.get(n..).ok_or_else(invalid)?;
    Ok(())
}

fn fixed(bytes: &mut &[u8], n: usize) -> io::Result<()> {
    if u32::deserialize(bytes).map_err(|_| invalid())? as usize != n {
        return Err(invalid());
    }
    skip(bytes, n)
}

const OUTPOINT: usize = 64 + 4;
fn attempt(bytes: &mut &[u8]) -> io::Result<()> {
    skip(bytes, 2 + 3 * 64 + OUTPOINT)?;
    fixed(bytes, KEY)?;
    skip(bytes, 6 * 64 + 8 + 4 + 8)?;
    fixed(bytes, SIG)
}

fn signatures(algo: u8, wire: &[u8]) -> io::Result<usize> {
    let mut bytes;
    if algo == crate::pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1 {
        crate::palw_tb1::carriage_block::decode(wire)?;
        return Ok(crate::palw_tb1::carriage::QUORUM + 1);
    }
    let n = if is_palw_attempt_algo_id(algo) {
        if let Some(material) = wire.strip_prefix(&PALW_ATTEMPT_MATERIAL_WIRE_MAGIC_V3) {
            bytes = material;
            skip(&mut bytes, 2)?;
            attempt(&mut bytes)?;
            // Ready: version, session, consent, claim, execution key, root.
            skip(&mut bytes, 2 + 5 * 64)?;
            if u32::deserialize(&mut bytes).map_err(|_| invalid())? != 1 {
                return Err(invalid());
            }
            PalwMaterialScopeV1::deserialize(&mut bytes).map_err(|_| invalid())?;
            let providers = u32::deserialize(&mut bytes).map_err(|_| invalid())? as usize;
            if !(2..=PALW_MATERIAL_MAX_PROVIDERS_V3).contains(&providers) {
                return Err(invalid());
            }
            skip(&mut bytes, providers * OUTPOINT)?;
            if u32::deserialize(&mut bytes).map_err(|_| invalid())? as usize != providers {
                return Err(invalid());
            }
            for _ in 0..providers {
                fixed(&mut bytes, SIG)?;
            }
            fixed(&mut bytes, SIG)?; // seal
            providers + 2
        } else {
            bytes = wire.strip_prefix(&PALW_ATTEMPT_V2_WIRE_MAGIC).ok_or_else(invalid)?;
            attempt(&mut bytes)?;
            1
        }
    } else if algo == POW_ALGO_ID_PALW_ROUND_V1 {
        if let Some(v2) = wire.strip_prefix(&PALW_EXEC_V2_CARRIAGE_MAGIC) {
            bytes = v2;
            skip(&mut bytes, 1 + 2 * 64)?;
            PalwExecSubtypeV2::deserialize(&mut bytes).map_err(|_| invalid())?;
            Option::<PalwExecTxPermitV2>::deserialize(&mut bytes).map_err(|_| invalid())?;
            Option::<PalwWorkSliceV1>::deserialize(&mut bytes).map_err(|_| invalid())?;
            skip(&mut bytes, 64 + OUTPOINT)?;
        } else {
            bytes = wire.strip_prefix(&PALW_EXEC_CARRIAGE_MAGIC_V1).ok_or_else(invalid)?;
            skip(&mut bytes, 1 + 64 + 8 + 2 + OUTPOINT)?;
        }
        fixed(&mut bytes, KEY)?;
        fixed(&mut bytes, SIG)?;
        1
    } else if algo == POW_ALGO_ID_PALW_RECEIPT_V3 {
        if let Some(v4) = wire.strip_prefix(&PALW_RECEIPT_V4_CARRIAGE_MAGIC) {
            bytes = v4;
            skip(&mut bytes, 2 + 4 * 64 + 4 + 2 * OUTPOINT)?;
            fixed(&mut bytes, KEY)?;
            PalwRedemptionAuthV4::deserialize(&mut bytes).map_err(|_| invalid())?;
            fixed(&mut bytes, KEY)?;
            fixed(&mut bytes, SIG)?;
            fixed(&mut bytes, SIG)?;
            2
        } else {
            if let Some(v39) = wire.strip_prefix(&PALW_NATIVE_RECEIPT_CARRIAGE_MAGIC_V39) {
                bytes = v39;
                skip(&mut bytes, 2 + 3 * 64 + 4 + OUTPOINT)?;
            } else {
                bytes = wire.strip_prefix(&PALW_FP_V3_SPEND_CARRIAGE_MAGIC).ok_or_else(invalid)?;
                skip(&mut bytes, 2 + 4 * 64 + 4 + OUTPOINT)?;
            }
            fixed(&mut bytes, KEY)?;
            fixed(&mut bytes, SIG)?;
            1
        }
    } else {
        // No PALW signature verifier on the remaining admitted algorithms.
        // The header classifier independently rejects unknown algorithms.
        return Ok(0);
    };
    if !bytes.is_empty() {
        return Err(invalid());
    }
    Ok(n)
}

fn header_usage(header: &Header) -> io::Result<Usage> {
    Scheme::MlDsa87.cost().times(signatures(header.pow_algo_id, &header.palw_commitment)? as u64)
}

impl Block {
    pub fn reserve_header(&mut self, header: &Header) -> io::Result<()> {
        self.reserve(header_usage(header)?, Declaration::default())?.finish().map(drop)
    }
}

pub fn check_header(genesis: Hash64, header: &Header) -> io::Result<()> {
    if super::activation::boundary(genesis).is_some_and(|from| header.daa_score >= from) {
        Block::default().reserve_header(header)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_receipt_v4::{PalwReceiptSpendEnvelopeV4, PalwReceiptSpendUnsignedV4},
        tx::TransactionOutpoint,
    };
    #[test]
    fn receipt_budgets_both_approvals_before_opening_the_vectors() {
        let h = Hash64::from_u64_word;
        let executor_bond = TransactionOutpoint::new(h(3), 0);
        let authorization = PalwRedemptionAuthV4 {
            version: 4,
            network_domain: h(1),
            claim_id: h(2),
            executor_bond,
            quantum_lo: 0,
            quantum_hi: 1,
            beacon_rule: 0,
            builder_fee_bps: 0,
            expiry_daa: 10,
        };
        let spend = PalwReceiptSpendUnsignedV4 {
            version: 4,
            network_domain: h(1),
            challenge: h(4),
            claim_id: h(2),
            quantum_index: 0,
            beacon_block: h(5),
            executor_bond,
            builder_bond: TransactionOutpoint::new(h(6), 1),
            builder_pubkey: vec![7; KEY],
            authorization,
            executor_pubkey: vec![8; KEY],
            authorization_signature: vec![9; SIG],
        };
        let mut raw = PALW_RECEIPT_V4_CARRIAGE_MAGIC.to_vec();
        raw.extend(borsh::to_vec(&PalwReceiptSpendEnvelopeV4 { spend, builder_signature: vec![10; SIG] }).unwrap());
        let count = |bytes: &[u8]| signatures(POW_ALGO_ID_PALW_RECEIPT_V3, bytes);
        assert_eq!(count(&raw).unwrap(), 2);
        assert!(count(&raw[..raw.len() - 1]).is_err());
        let last = raw.len() - SIG;
        raw[last - 4..last].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(count(&raw).is_err());
    }
}
