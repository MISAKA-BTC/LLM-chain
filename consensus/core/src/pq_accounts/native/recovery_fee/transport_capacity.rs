//! Isolated same-block recovery capacity. These checks neither authenticate
//! votes nor reserve a slot. The caller must verify the canonical manifest,
//! exact seats, fee authority and signatures in the same selected view.
use super::isolated_v1;
pub use crate::palw_tb1::stage_capacity::Resources;
use crate::{
    config::params::Params,
    constants::{MAX_SOMPI, TRANSIENT_BYTE_TO_MASS_FACTOR, TX_VERSION},
    mass::{MassCalculator, transaction_estimated_serialized_size},
    mldsa87_primitives::{MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    palw_mode_v2::{PALW_MIRRORED_STANDARD_TX_MASS, PALW_STANDARD_TX_BYTES},
    palw_state_v2::{PALW_OBJECT_CHUNK_MAX_BYTES, PALW_OBJECT_CHUNK_MAX_COUNT},
    pq_accounts::native,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::VerifiableTransaction,
};
use misaka_pq_auth::account::{KEY_PAIR_BYTES, SIGNATURE_PAIR_BYTES, recovery_fee::Operation};

const HEADER: usize = 140;
const ROW: usize = 1 + SIGNATURE_PAIR_BYTES - MLDSA87_SIGNATURE_LEN;

/// Disjoint claims in the selected block, including consumed capacity and
/// retained stock. The final field sums all protected native storage Mass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reservations {
    pub used: Resources,
    pub tb1: Resources,
    pub court: Resources,
    pub gc2: Resources,
    pub storage_mass: u64,
}

/// Trusted profile and reservation inputs. Verification work is in the
/// shared calendar's units, including any required repeated checks. Neither
/// work coefficient is a fee rate. No public preset is implied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub total: Resources,
    pub storage_mass: u64,
    pub reserved: Reservations,
    pub opens_daa: u64,
    pub expires_daa: u64,
    pub ml_verify_work: u64,
    pub slh_verify_work: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub tx_bytes: u64,
    pub fragment_bytes: Vec<u64>,
    pub required: Resources,
    pub storage_mass: u64,
    pub ml_verifications: u64,
    pub slh_verifications: u64,
    pub fee: u64,
    pub remaining: Resources,
    pub remaining_storage_mass: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidBudget,
    OutsideWindow,
    InvalidTransaction,
    InvalidFragments,
    InvalidFee,
    WrongStorageMass,
    OverTransactionLimit,
    ReservationConflict,
    InsufficientStorage,
    InsufficientCapacity { required: Resources, available: Resources },
    Overflow,
}

fn fragments_cost(fragments: &[&[u8]]) -> Result<(u8, u64, Vec<u64>), Error> {
    if fragments.is_empty() || fragments.len() > PALW_OBJECT_CHUNK_MAX_COUNT as usize {
        return Err(Error::InvalidFragments);
    }
    let mut previous = None;
    let mut votes = 0u64;
    let mut lengths = Vec::with_capacity(fragments.len());
    for (index, &part) in fragments.iter().enumerate() {
        if part.len() > PALW_OBJECT_CHUNK_MAX_BYTES
            || part.len() < HEADER + ROW
            || (part.len() - HEADER) % ROW != 0
            || !part.starts_with(b"PQVOTE/V1")
            || !matches!(part[9], b'F' | b'A')
            || part[..138] != fragments[0][..138]
            || part[138] as usize != index
            || part[139] as usize != fragments.len()
        {
            return Err(Error::InvalidFragments);
        }
        for row in part[HEADER..].chunks_exact(ROW) {
            if row[0] >= 64 || previous.is_some_and(|seat| seat >= row[0]) {
                return Err(Error::InvalidFragments);
            }
            previous = Some(row[0]);
            votes += 1;
        }
        lengths.push(part.len() as u64);
    }
    Ok((fragments[0][9], votes, lengths))
}

pub fn preflight(
    params: &Params,
    tx: &impl VerifiableTransaction,
    fragments: &[&[u8]],
    daa: u64,
    budget: &Budget,
) -> Result<Report, Error> {
    if budget.total.0.contains(&u64::MAX)
        || budget.storage_mass == u64::MAX
        || budget.ml_verify_work == 0
        || budget.slh_verify_work == 0
        || params.mass_per_tx_byte == 0
        || budget.expires_daa == u64::MAX
        || budget.opens_daa > budget.expires_daa
    {
        return Err(Error::InvalidBudget);
    }
    if !(budget.opens_daa..=budget.expires_daa).contains(&daa) {
        return Err(Error::OutsideWindow);
    }
    let (purpose, mut slh, fragment_bytes) = fragments_cost(fragments)?;
    let raw = tx.tx();
    if raw.version != TX_VERSION
        || raw.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || raw.gas != 0
        || raw.payload.is_empty()
        || raw.payload.len() as u64 > PALW_STANDARD_TX_BYTES
        || raw.inputs.is_empty()
        || raw.inputs.len() > params.max_tx_inputs
        || raw.outputs.len() > params.max_tx_outputs
    {
        return Err(Error::InvalidTransaction);
    }
    let mut ml = 0u64;
    let mut fee_limit = MAX_SOMPI;
    if purpose == b'A' {
        let frame = isolated_v1::frame(raw).map_err(|_| Error::InvalidTransaction)?;
        if frame.terms.operation != Operation::CryptoRecoveryActivate {
            return Err(Error::InvalidTransaction);
        }
        if daa > frame.terms.expires_daa {
            return Err(Error::OutsideWindow);
        }
        fee_limit = frame.terms.fee_limit;
        slh += 1;
    } else {
        // Registered ordinary spend under the still-active normal policy.
        for input in &raw.inputs {
            if native::is_dual_witness(input) {
                slh += 1;
            } else if input.sig_op_count != 1
                || !input.signature_script.starts_with(native::MAGIC)
                || input.signature_script.len() != native::MAGIC.len() + KEY_PAIR_BYTES + MLDSA87_SIGNATURE_LEN
                || input.signature_script.len() > params.max_signature_script_len
            {
                return Err(Error::InvalidTransaction);
            }
            ml += 1;
        }
    }

    let mut spent = 0u64;
    for i in 0..raw.inputs.len() {
        let entry = tx.utxo(i).ok_or(Error::InvalidTransaction)?;
        if entry.amount == 0 || p2pkh_mldsa87_payload(&entry.script_public_key).is_none() {
            return Err(Error::InvalidTransaction);
        }
        spent = spent.checked_add(entry.amount).ok_or(Error::Overflow)?;
    }
    let mut change = 0u64;
    for output in &raw.outputs {
        if output.value == 0 || p2pkh_mldsa87_payload(&output.script_public_key).is_none() {
            return Err(Error::InvalidTransaction);
        }
        change = change.checked_add(output.value).ok_or(Error::Overflow)?;
    }
    let fee = spent.checked_sub(change).filter(|&fee| fee > 0 && fee <= fee_limit && spent <= MAX_SOMPI).ok_or(Error::InvalidFee)?;
    let tx_bytes =
        transaction_estimated_serialized_size(raw).max(borsh::object_length(raw).map_err(|_| Error::InvalidTransaction)? as u64);
    let tx_limit = params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS);
    if tx_bytes > PALW_STANDARD_TX_BYTES {
        return Err(Error::OverTransactionLimit);
    }
    // The standard calculator expects validated coefficients. Check a
    // conservative arithmetic bound even for an isolated profile override.
    let sigops: u64 = raw.inputs.iter().map(|i| u64::from(i.sig_op_count)).sum();
    tx_bytes
        .checked_mul(params.mass_per_tx_byte)
        .and_then(|n| n.checked_add(tx_bytes.checked_mul(params.mass_per_script_pub_key_byte)?))
        .and_then(|n| n.checked_add(sigops.checked_mul(params.mass_per_sig_op)?))
        .ok_or(Error::Overflow)?;
    let calculator = MassCalculator::new_with_consensus_params(params);
    let masses = calculator.calc_non_contextual_masses(raw);
    let storage_mass = calculator.calc_contextual_masses(tx).ok_or(Error::WrongStorageMass)?.storage_mass;
    if raw.mass() != storage_mass {
        return Err(Error::WrongStorageMass);
    }
    if masses.max().max(storage_mass) > tx_limit {
        return Err(Error::OverTransactionLimit);
    }
    let mut compute = masses.compute_mass;
    let mut transient = masses.transient_mass;
    let mut bytes = tx_bytes;
    // A fragment has no UTXO, tx header or signature script. Charge its
    // complete framed bytes once, then account each vote's verification.
    for &len in &fragment_bytes {
        let c = len.checked_mul(params.mass_per_tx_byte).ok_or(Error::Overflow)?;
        let t = len.checked_mul(TRANSIENT_BYTE_TO_MASS_FACTOR).ok_or(Error::Overflow)?;
        if c.max(t) > tx_limit {
            return Err(Error::OverTransactionLimit);
        }
        compute = compute.checked_add(c).ok_or(Error::Overflow)?;
        transient = transient.checked_add(t).ok_or(Error::Overflow)?;
        bytes = bytes.checked_add(len).ok_or(Error::Overflow)?;
    }
    let work = ml
        .checked_mul(budget.ml_verify_work)
        .and_then(|n| n.checked_add(slh.checked_mul(budget.slh_verify_work)?))
        .ok_or(Error::Overflow)?;
    // One write, one transport and one retained copy of the complete
    // data. The host reserves block framing, indexes and other copies in used.
    let required = Resources([compute, transient, work, bytes, bytes, bytes]);
    let mut available = budget.total;
    available.0[0] = available.0[0].min(params.max_block_mass);
    available.0[1] = available.0[1].min(params.max_block_mass);
    let r = budget.reserved;
    for protected in [r.used, r.tb1, r.court, r.gc2] {
        available = available.subtract(protected).ok_or(Error::ReservationConflict)?;
    }
    let remaining = available.subtract(required).ok_or(Error::InsufficientCapacity { required, available })?;
    let remaining_storage_mass = budget
        .storage_mass
        .min(params.max_block_mass)
        .checked_sub(r.storage_mass)
        .ok_or(Error::ReservationConflict)?
        .checked_sub(storage_mass)
        .ok_or(Error::InsufficientStorage)?;
    Ok(Report {
        tx_bytes,
        fragment_bytes,
        required,
        storage_mass,
        ml_verifications: ml,
        slh_verifications: slh,
        fee,
        remaining,
        remaining_storage_mass,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Hash64,
        config::params::palw_t12_shipped_params,
        mldsa87_primitives::p2pkh_mldsa87_spk,
        pq_accounts::native::recovery_fee::Terms,
        tx::{PopulatedTransaction, Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
    };

    fn budget() -> Budget {
        let none = Resources([0; 6]);
        Budget {
            total: Resources([500_000; 6]),
            storage_mass: 500_000,
            reserved: Reservations { used: none, tb1: none, court: none, gc2: none, storage_mass: 0 },
            opens_daa: 50,
            expires_daa: 80,
            ml_verify_work: 7,
            slh_verify_work: 127,
        }
    }

    // Synthetic bytes of the exact fixed lengths. This tests transport cost,
    // not signature acceptance or the presence of a valid plan.
    fn fragment(purpose: u8, index: u8, count: u8, seats: &[u8]) -> Vec<u8> {
        let mut frame = b"PQVOTE/V1".to_vec();
        frame.push(purpose);
        frame.extend_from_slice(&[7; 128]);
        frame.extend_from_slice(&[index, count]);
        for &seat in seats {
            frame.push(seat);
            frame.resize(frame.len() + 29_792, 0);
        }
        frame
    }

    fn carrier(params: &Params, purpose: u8) -> (Transaction, UtxoEntry) {
        let signature = if purpose == b'F' {
            let mut sig = native::MAGIC.to_vec();
            sig.resize(8 + 2656 + 4627, 0);
            sig
        } else {
            let terms = Terms { operation: Operation::CryptoRecoveryActivate, nonce: 2, expires_daa: 80, fee_limit: 100_000 };
            isolated_v1::Witness { terms, keys: &[0; 2656], signature: &[0; 29_792] }.encode().unwrap()
        };
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(5), 0), signature, 8, 1);
        let script = p2pkh_mldsa87_spk(&[4; 64]);
        let entry = UtxoEntry::new(100_000_000, script.clone(), 10, false);
        let tx = Transaction::new(
            TX_VERSION,
            vec![input],
            vec![TransactionOutput::new(99_900_000, script)],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1; 512],
        );
        let mass = MassCalculator::new_with_consensus_params(params)
            .calc_contextual_masses(&PopulatedTransaction::new(&tx, vec![entry.clone()]))
            .unwrap();
        tx.set_mass(mass.storage_mass);
        (tx, entry)
    }

    #[test]
    fn four_and_seven_seat_recovery_share_the_real_block_mass_limit() {
        let p = palw_t12_shipped_params();
        for purpose in [b'F', b'A'] {
            let (raw, entry) = carrier(&p, purpose);
            let tx = PopulatedTransaction::new(&raw, vec![entry]);
            let four = fragment(purpose, 0, 1, &[0, 1, 3]);
            let result = preflight(&p, &tx, &[&four], 50, &budget()).unwrap();
            assert_eq!(result.fee, 100_000);
            assert_eq!(result.fragment_bytes, vec![89_519]);
            let expected = if purpose == b'F' { (1, 3, 390_348) } else { (0, 4, 491_136) };
            assert_eq!((result.ml_verifications, result.slh_verifications, result.required.0[1]), expected);
            assert_eq!(result.required.0[2], expected.0 * 7 + expected.1 * 127);
            assert_eq!(result.required.0[5], result.tx_bytes + 89_519);
            let left = fragment(purpose, 0, 2, &[0, 1, 3]);
            let right = fragment(purpose, 1, 2, &[4, 6]);
            let Err(Error::InsufficientCapacity { required, available }) = preflight(&p, &tx, &[&left, &right], 80, &budget()) else {
                panic!("seven seats must not bypass the shared block ceiling")
            };
            assert!(required.0[1] > available.0[1]);
            eprintln!("purpose={} four={result:?} seven={required:?} available={available:?}", purpose as char);
        }
    }

    #[test]
    fn protects_other_lanes_and_refuses_unfunded_or_stale_work() {
        let p = palw_t12_shipped_params();
        let (raw, entry) = carrier(&p, b'A');
        let tx = PopulatedTransaction::new(&raw, vec![entry]);
        let part = fragment(b'A', 0, 1, &[0, 1, 2]);
        let check = |daa, b: &Budget| preflight(&p, &tx, &[&part], daa, b);
        let b = budget();
        let cost = check(80, &b).unwrap();
        assert_eq!(check(81, &b), Err(Error::OutsideWindow));
        assert_eq!(check(49, &b), Err(Error::OutsideWindow));
        let mut exact = b;
        exact.total = cost.required;
        exact.storage_mass = cost.storage_mass;
        assert_eq!(check(80, &exact).unwrap().remaining, Resources([0; 6]));
        for i in 0..6 {
            let mut low = exact;
            low.total.0[i] -= 1;
            assert!(matches!(check(80, &low), Err(Error::InsufficientCapacity { .. })));
        }
        for lane in 0..4 {
            let mut low = exact;
            let r = &mut low.reserved;
            let row = match lane {
                0 => &mut r.used,
                1 => &mut r.tb1,
                2 => &mut r.court,
                _ => &mut r.gc2,
            };
            row.0[1] = 1;
            assert!(matches!(check(80, &low), Err(Error::InsufficientCapacity { .. })));
        }
        assert!(cost.storage_mass > 0);
        exact.reserved.storage_mass = 1;
        assert_eq!(check(80, &exact), Err(Error::InsufficientStorage));
        assert_eq!(check(80, &Budget { slh_verify_work: u64::MAX, ..b }), Err(Error::Overflow));
        raw.set_mass(raw.mass() + 1);
        assert_eq!(check(80, &b), Err(Error::WrongStorageMass));
    }

    #[test]
    fn malformed_or_partial_signature_material_is_not_a_cheaper_manifest() {
        let a = fragment(b'A', 0, 2, &[0, 1]);
        let b = fragment(b'A', 1, 2, &[3]);
        assert!(fragments_cost(&[&a, &b]).is_ok());
        assert_eq!(fragments_cost(&[&a]), Err(Error::InvalidFragments));
        assert_eq!(fragments_cost(&[&b, &a]), Err(Error::InvalidFragments));
        for invalid in
            [fragment(b'F', 1, 2, &[3]), fragment(b'A', 1, 2, &[1]), fragment(b'A', 1, 2, &[2, 3, 4, 5]), b[..b.len() - 1].to_vec()]
        {
            assert_eq!(fragments_cost(&[&a, &invalid]), Err(Error::InvalidFragments));
        }
    }
}
