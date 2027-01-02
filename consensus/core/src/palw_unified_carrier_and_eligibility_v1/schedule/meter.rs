//! Candidate linear charge table over authenticated native block facts. A
//! profile chooses all coefficients and caps together. Logical bytes use
//! canonical Borsh encodings and native masses retain their native units.
use super::*;
use crate::{block::Block, mass::MassCalculator, subnets::SUBNETWORK_ID_PALW_LIFECYCLE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CarrierMeter {
    pub block: Cad1FlowVectorV1,
    pub byte: Cad1FlowVectorV1,
    pub compute_mass: Cad1FlowVectorV1,
    pub transient_mass: Cad1FlowVectorV1,
    pub lifecycle: Cad1FlowVectorV1,
}

impl CarrierMeter {
    pub fn rows(self) -> [Cad1FlowVectorV1; 5] {
        [self.block, self.byte, self.compute_mass, self.transient_mass, self.lifecycle]
    }

    pub fn valid(self, cap: Cad1FlowVectorV1) -> bool {
        self.block.carrier_space > 0
            && self.byte.wire_bytes > 0
            && self.compute_mass.deterministic_work > 0
            && self.transient_mass.parse_and_expand_bytes > 0
            && self.lifecycle.control_operations > 0
            && self.rows().iter().all(|row| row.fits_within(&cap))
            && cap.as_array().iter().all(|&v| v != 0)
            && (0..cap.as_array().len()).all(|i| self.rows().iter().any(|row| row.as_array()[i] > 0))
    }

    pub fn measure(self, block: &Block, masses: &MassCalculator) -> Option<(u64, Cad1FlowVectorV1)> {
        // Length prefixes for the native transaction vector; hash caches in
        // header/transaction are treated exactly as in their Borsh codec.
        let mut bytes = 4u64
            .checked_add(u64::try_from(borsh::object_length(&*block.header).ok()?).ok()?)?
            .checked_add(u64::try_from(borsh::object_length(&*block.evm_payload).ok()?).ok()?)?;
        // An unsigned TB1 projection has an empty Borsh vector. Its length
        // prefix is already present; charge only the missing proof bytes.
        // The signed pass must cost exactly the same and validates the proof.
        if block.header.pow_algo_id == crate::pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1 {
            let size = crate::palw_tb1::carriage_block::BYTES;
            match block.header.palw_commitment.len() {
                0 => bytes = bytes.checked_add(u64::try_from(size).ok()?)?,
                n if n == size => (),
                _ => return None,
            }
        }
        let (mut compute, mut transient, mut lifecycle) = (0u64, 0u64, 0u64);
        for tx in block.transactions.iter() {
            bytes = bytes.checked_add(u64::try_from(borsh::object_length(tx).ok()?).ok()?)?;
            let cost = masses.calc_non_contextual_masses(tx);
            compute = compute.checked_add(cost.compute_mass)?;
            transient = transient.checked_add(cost.transient_mass)?;
            lifecycle = lifecycle.checked_add(u64::from(tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE))?;
        }
        let mut axes = [0u64; 10];
        for (row, units) in self.rows().into_iter().zip([1, bytes, compute, transient, lifecycle]) {
            for (axis, coefficient) in axes.iter_mut().zip(row.as_array()) {
                *axis = axis.checked_add(units.checked_mul(coefficient)?)?;
            }
        }
        Some((bytes, Cad1FlowVectorV1::from_array(axes)))
    }

    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        let row = Cad1FlowVectorV1::from_array([1; 10]);
        Self { block: row, byte: row, compute_mass: row, transient_mass: row, lifecycle: row }
    }
}

#[test]
fn w12_control_projection_reserves_exact_signed_header_on_every_axis() {
    use crate::{header::Header, palw_tb1::carriage_block, pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1};
    let meter = CarrierMeter::fixture();
    let masses = MassCalculator::new(1, 10, 10_000, 1_000_000_000_000);
    let mut h = Header::from_precomputed_hash(Hash64::from_u64_word(2), vec![Hash64::from_u64_word(1)]);
    let measure = |header: &Header| meter.measure(&Block::from_header(header.clone()), &masses);
    let plain = measure(&h).unwrap();
    h.pow_algo_id = POW_ALGO_ID_TB1_CONTROL_V1;
    let unsigned = measure(&h).unwrap();
    assert_eq!(unsigned.0 - plain.0, carriage_block::BYTES as u64);
    h.palw_commitment.resize(carriage_block::BYTES, 1);
    assert_eq!(measure(&h), Some(unsigned));
    h.palw_commitment.pop();
    assert!(measure(&h).is_none());
    h.palw_commitment.extend([1, 1]);
    assert!(measure(&h).is_none());
}
