//! Isolated selected-edge admission. The carrier publishes the signed
//! preimages, never a caller-chosen state delta or authenticated book.
use super::{CheckedBooking, invalid, verify_at_parent};
use crate::palw_tb1::rebootstrap::RecoveryPurpose;
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2},
    palw_tb1::common_role::handover::generation::{
        Rules,
        edge_contract::{
            Funding,
            anchor::{
                consent::Consent,
                fees::{HolderBudget, HolderQuote, preflight::ConsistencyFee},
                request::{BookingRequest, PaidRequest, ServiceTemplate},
            },
            book::{MAX_COINS, MAX_SLOTS, Slot},
        },
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionInput, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use borsh::BorshDeserialize;
use std::io;

pub const TAG: &[u8; 8] = b"TB1EBK01";

pub fn enabled(params: &Params, daa: u64) -> bool {
    Rules::ordinary_edge_supply_at(params, daa)
}

fn take<'a, const N: usize>(bytes: &mut &'a [u8]) -> io::Result<&'a [u8; N]> {
    let (head, tail) = bytes.split_at_checked(N).ok_or_else(invalid)?;
    *bytes = tail;
    head.try_into().map_err(|_| invalid())
}

fn count(bytes: &mut &[u8], limit: usize, width: usize) -> io::Result<usize> {
    let n = u16::from_le_bytes(*take(bytes)?) as usize;
    if n > limit || n > bytes.len() / width {
        return Err(invalid());
    }
    Ok(n)
}

struct Batch {
    owner: [u8; 64],
    coins: Vec<([u8; 64], u32)>,
    duties: Vec<Slot>,
}

impl Batch {
    fn read(bytes: &mut &[u8]) -> io::Result<Self> {
        let owner = *take(bytes)?;
        let n = count(bytes, MAX_COINS, 68)?;
        let mut coins = Vec::with_capacity(n);
        for _ in 0..n {
            coins.push((*take(bytes)?, u32::from_le_bytes(*take(bytes)?)));
        }
        let n = count(bytes, MAX_SLOTS, 88)?;
        let mut duties = Vec::with_capacity(n);
        for _ in 0..n {
            let (start, end, load) = BorshDeserialize::deserialize(bytes).map_err(|_| invalid())?;
            duties.push(Slot { start, end, load });
        }
        Ok(Self { owner, coins, duties })
    }

    fn funding(&self) -> Funding<'_> {
        Funding { owner: self.owner, coins: &self.coins, duties: &self.duties }
    }
}

fn put_count(out: &mut Vec<u8>, n: usize, limit: usize) -> io::Result<()> {
    if n > limit {
        return Err(invalid());
    }
    out.extend(u16::try_from(n).map_err(|_| invalid())?.to_le_bytes());
    Ok(())
}

fn put_batch(out: &mut Vec<u8>, batch: &Funding<'_>) -> io::Result<()> {
    out.extend(batch.owner);
    put_count(out, batch.coins.len(), MAX_COINS)?;
    for coin in batch.coins {
        borsh::to_writer(&mut *out, coin)?;
    }
    put_count(out, batch.duties.len(), MAX_SLOTS)?;
    for slot in batch.duties {
        borsh::to_writer(&mut *out, &(slot.start, slot.end, slot.load))?;
    }
    Ok(())
}

// Bit 2: the entire cohort uses fixed-width Consistent terms. Bit 1
// belongs only to exact quotes. No mode changes within a lineage.
const CONSISTENCY: u8 = 4;

enum Budget<'a> {
    Exact(HolderBudget<'a>),
    Scoped(&'a [ConsistencyFee], u64),
}

pub fn encode_consistency(
    parent: Hash64,
    request: &BookingRequest<'_>,
    fees: &[ConsistencyFee],
    total_cap: u64,
    consent: &[Consent<'_>],
) -> io::Result<Vec<u8>> {
    let mut out = TAG.to_vec();
    out.extend(parent.as_bytes());
    borsh::to_writer(&mut out, &request.role)?;
    put_batch(&mut out, &request.funding)?;
    out.push(CONSISTENCY | u8::from(request.paid.is_some()));
    if let Some(paid) = &request.paid {
        borsh::to_writer(&mut out, &(paid.exec, paid.panel))?;
        put_batch(&mut out, &paid.funding)?;
    }
    if total_cap == 0 || fees.is_empty() || fees.len() > MAX_COINS || consent.is_empty() {
        return Err(invalid());
    }
    out.extend(total_cap.to_le_bytes());
    let mut rows = fees.iter();
    for (index, batch) in std::iter::once(&request.funding).chain(request.paid.iter().map(|p| &p.funding)).enumerate() {
        if batch.coins.is_empty() {
            return Err(invalid());
        }
        for &(id, n) in batch.coins {
            let q = rows.next().ok_or_else(invalid)?;
            if q.point != TransactionOutpoint::new(Hash64::from_bytes(id), n)
                || q.dealer >= 4
                || q.sender >= 4
                || (q.purpose == RecoveryPurpose::Role) != (index == 0)
            {
                return Err(invalid());
            }
            out.extend([q.purpose.ordinal() as u8, q.dealer, q.sender]);
            out.extend(q.payer.as_bytes());
            for v in [q.fee, q.change, q.mass, q.cap] {
                out.extend(v.to_le_bytes());
            }
        }
    }
    if rows.next().is_some() {
        return Err(invalid());
    }
    put_count(&mut out, consent.len(), fees.len())?;
    for c in consent {
        out.extend_from_slice(c.key);
        out.extend_from_slice(c.signature);
    }
    Ok(out)
}

pub fn encode(
    parent: Hash64,
    request: &BookingRequest<'_>,
    budget: &HolderBudget<'_>,
    consent: &[Consent<'_>],
) -> io::Result<Vec<u8>> {
    let mut out = TAG.to_vec();
    out.extend(parent.as_bytes());
    borsh::to_writer(&mut out, &request.role)?;
    put_batch(&mut out, &request.funding)?;
    // Bit 0 denotes a paid batch. Bit 1 adds a storage mass per quote.
    // Keep the original representation canonical for all-zero batches.
    let with_mass = budget.quotes.iter().any(|q| q.unsigned.mass() != 0);
    out.push(u8::from(request.paid.is_some()) | (u8::from(with_mass) << 1));
    if let Some(paid) = &request.paid {
        borsh::to_writer(&mut out, &(paid.exec, paid.panel))?;
        put_batch(&mut out, &paid.funding)?;
    }
    out.extend(budget.total_cap.to_le_bytes());
    let coins = std::iter::once(&request.funding)
        .chain(request.paid.iter().map(|p| &p.funding))
        .flat_map(|batch| batch.coins.iter().map(move |coin| (batch.owner, coin)));
    let mut quotes = budget.quotes.iter();
    for (owner, &(id, index)) in coins {
        let q = quotes.next().ok_or_else(invalid)?;
        let point = TransactionOutpoint::new(Hash64::from_bytes(id), index);
        if owner != q.reservation.as_bytes()
            || q.packet.is_empty()
            || *q.unsigned != unsigned(point, q.payer_address, q.change, q.packet).with_mass(q.unsigned.mass())
        {
            return Err(invalid());
        }
        out.extend(q.payer_address.as_bytes());
        if with_mass {
            out.extend(q.unsigned.mass().to_le_bytes());
        }
        borsh::to_writer(&mut out, &(q.fee, q.change, q.cap, q.packet))?;
    }
    if quotes.next().is_some() || budget.quotes.is_empty() || consent.is_empty() {
        return Err(invalid());
    }
    put_count(&mut out, consent.len(), budget.quotes.len().min(MAX_COINS))?;
    for c in consent {
        out.extend_from_slice(c.key);
        out.extend_from_slice(c.signature);
    }
    Ok(out)
}

fn unsigned(point: TransactionOutpoint, payer: Hash64, change: u64, packet: &[u8]) -> Transaction {
    Transaction::new(
        TX_VERSION,
        vec![TransactionInput::new(point, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
        vec![TransactionOutput::new(change, p2pkh_mldsa87_spk(&payer.as_bytes()))],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0,
        packet.to_vec(),
    )
}

/// Producer-side snapshot only. The decoder and the native verifier
/// independently reconstruct the same input list from the signed payload.
pub fn fee_inputs(payload: &[u8], parent: Hash64) -> io::Result<Vec<TransactionOutpoint>> {
    decode(payload, parent, |_, budget, _| {
        let budget = match budget {
            Budget::Scoped(fees, _) => return Ok(fees.iter().map(|fee| fee.point).collect()),
            Budget::Exact(exact) => exact,
        };
        budget
            .quotes
            .iter()
            .map(|q| {
                let [input] = q.unsigned.inputs.as_slice() else { return Err(invalid()) };
                Ok(input.previous_outpoint)
            })
            .collect()
    })
}

pub fn verify(
    params: &Params,
    history: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    context: &PalwBlockContextV2,
    tx: &Transaction,
    available: impl FnMut(TransactionOutpoint) -> io::Result<UtxoEntry>,
) -> io::Result<CheckedBooking> {
    if !enabled(params, context.daa_score)
        || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || !tx.id_is_current()
        || tx.inputs.is_empty()
    {
        return Err(invalid());
    }
    let parent = state.last_point().ok_or_else(invalid)?.block;
    decode(&tx.payload, parent, |request, budget, consents| {
        let budget = match budget {
            Budget::Scoped(fees, cap) => {
                return super::verify_scoped_at_parent(state, params, history, context, request, fees, cap, consents, available);
            }
            Budget::Exact(exact) => exact,
        };
        verify_at_parent(
            state,
            params,
            history,
            Hash64::from_bytes(request.funding.owner),
            context,
            request,
            budget,
            consents,
            available,
        )
    })
}

/// Borrow the two existing envelopes. Inspect their exact extents before
/// allocating coins, slots, consent vectors or nested unsigned quotes. No
/// quote authorizes its future transaction here. The full decoder still
/// checks all fee, funding, cap, payer and assignment constraints.
pub(crate) fn authorization_shape(payload: &[u8]) -> io::Result<(Hash64, Hash64, usize)> {
    use crate::mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN};
    fn skip(bytes: &mut &[u8], n: usize) -> io::Result<()> {
        *bytes = bytes.get(n..).ok_or_else(invalid)?;
        Ok(())
    }
    fn batch(bytes: &mut &[u8]) -> io::Result<(Hash64, usize)> {
        let id = Hash64::from_bytes(*take(bytes)?);
        let coins = count(bytes, MAX_COINS, 68)?;
        skip(bytes, coins * 68)?;
        let slots = count(bytes, MAX_SLOTS, 88)?;
        skip(bytes, slots * 88)?;
        Ok((id, coins))
    }
    let mut bytes = payload.strip_prefix(TAG).ok_or_else(invalid)?;
    let parent = Hash64::from_bytes(*take(&mut bytes)?);
    ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?;
    let (owner, role) = batch(&mut bytes)?;
    let [flags] = *take(&mut bytes)?;
    let scoped = flags & CONSISTENCY != 0;
    let with_mass = flags & 2 != 0;
    if flags & !(CONSISTENCY | 3) != 0 || scoped && with_mass {
        return Err(invalid());
    }
    let paid = if flags & 1 == 0 {
        0
    } else {
        for _ in 0..2 {
            ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?;
        }
        batch(&mut bytes)?.1
    };
    let rows = role.checked_add(paid).filter(|&n| n <= MAX_COINS).ok_or_else(invalid)?;
    let cap = u64::from_le_bytes(*take(&mut bytes)?);
    if scoped && (cap == 0 || role == 0 || flags & 1 != 0 && paid == 0) {
        return Err(invalid());
    }
    let mut nonzero_mass = false;
    for i in 0..rows {
        if scoped {
            let [purpose, dealer, sender] = *take::<3>(&mut bytes)?;
            let purpose = *RecoveryPurpose::ORDERED.get(purpose as usize).ok_or_else(invalid)?;
            if dealer >= 4 || sender >= 4 || (i < role) != (purpose == RecoveryPurpose::Role) {
                return Err(invalid());
            }
            skip(&mut bytes, 64 + 4 * 8)?;
        } else {
            skip(&mut bytes, 64)?;
            if with_mass {
                nonzero_mass |= u64::from_le_bytes(*take(&mut bytes)?) != 0;
            }
            skip(&mut bytes, 3 * 8)?;
            let length = u32::from_le_bytes(*take(&mut bytes)?) as usize;
            if length == 0 {
                return Err(invalid());
            }
            skip(&mut bytes, length)?;
        }
    }
    const CONSENT: usize = MLDSA87_PUBKEY_LEN + MLDSA87_SIGNATURE_LEN;
    let n = count(&mut bytes, rows, CONSENT)?;
    if n == 0 || n * CONSENT != bytes.len() || with_mass && !nonzero_mass {
        return Err(invalid());
    }
    Ok((parent, owner, n))
}

fn decode<T>(
    payload: &[u8],
    parent: Hash64,
    accept: impl FnOnce(BookingRequest<'_>, Budget<'_>, &[Consent<'_>]) -> io::Result<T>,
) -> io::Result<T> {
    let mut bytes = payload.strip_prefix(TAG).ok_or_else(invalid)?;
    if Hash64::from_bytes(*take(&mut bytes)?) != parent {
        return Err(invalid());
    }
    let role = ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?;
    let batch = Batch::read(&mut bytes)?;
    let [flags] = *take::<1>(&mut bytes)?;
    let with_mass = flags & 2 != 0;
    let scoped = flags & CONSISTENCY != 0;
    if scoped && with_mass {
        return Err(invalid());
    }
    let paid = match flags & !(2 | CONSISTENCY) {
        0 => None,
        1 => Some((
            ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?,
            ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?,
            Batch::read(&mut bytes)?,
        )),
        _ => return Err(invalid()),
    };
    let total_cap = u64::from_le_bytes(*take(&mut bytes)?);
    let mut packets = Vec::new();
    let mut fees = Vec::new();
    for (lane, batch) in std::iter::once(&batch).chain(paid.iter().map(|p| &p.2)).enumerate() {
        if scoped && (total_cap == 0 || batch.coins.is_empty()) {
            return Err(invalid());
        }
        for &(id, index) in &batch.coins {
            if scoped {
                let [purpose, dealer, sender] = *take::<3>(&mut bytes)?;
                let purpose = *RecoveryPurpose::ORDERED.get(purpose as usize).ok_or_else(invalid)?;
                if fees.len() >= MAX_COINS || dealer >= 4 || sender >= 4 || (purpose == RecoveryPurpose::Role) != (lane == 0) {
                    return Err(invalid());
                }
                let payer = Hash64::from_bytes(*take(&mut bytes)?);
                let (fee, change, mass, cap) = BorshDeserialize::deserialize(&mut bytes).map_err(|_| invalid())?;
                let point = TransactionOutpoint::new(Hash64::from_bytes(id), index);
                fees.push(ConsistencyFee { purpose, dealer, sender, point, payer, fee, change, mass, cap });
                continue;
            }
            if packets.len() >= MAX_COINS {
                return Err(invalid());
            }
            let payer = Hash64::from_bytes(*take(&mut bytes)?);
            let mass = if with_mass { u64::from_le_bytes(*take(&mut bytes)?) } else { 0 };
            let (fee, change, cap, len): (u64, u64, u64, u32) = BorshDeserialize::deserialize(&mut bytes).map_err(|_| invalid())?;
            let (packet, rest) = bytes.split_at_checked(len as usize).ok_or_else(invalid)?;
            if packet.is_empty() {
                return Err(invalid());
            }
            bytes = rest;
            let point = TransactionOutpoint::new(Hash64::from_bytes(id), index);
            packets.push((
                Hash64::from_bytes(batch.owner),
                payer,
                fee,
                change,
                cap,
                unsigned(point, payer, change, packet).with_mass(mass),
            ));
        }
    }
    if with_mass && packets.iter().all(|row| row.5.mass() == 0) {
        return Err(invalid());
    }
    let n = count(
        &mut bytes,
        packets.len() + fees.len(),
        crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    )?;
    if n == 0 {
        return Err(invalid());
    }
    let mut consents = Vec::with_capacity(n);
    for _ in 0..n {
        consents.push(Consent { key: take(&mut bytes)?, signature: take(&mut bytes)? });
    }
    if !bytes.is_empty() {
        return Err(invalid());
    }
    let quotes = packets
        .iter()
        .map(|(reservation, payer, fee, change, cap, tx)| HolderQuote {
            reservation: *reservation,
            payer_address: *payer,
            fee: *fee,
            change: *change,
            cap: *cap,
            unsigned: tx,
            packet: &tx.payload,
        })
        .collect::<Vec<_>>();
    let request = BookingRequest {
        role,
        funding: batch.funding(),
        paid: paid.as_ref().map(|(exec, panel, b)| PaidRequest { exec: *exec, panel: *panel, funding: b.funding() }),
    };
    let budget = if scoped { Budget::Scoped(&fees, total_cap) } else { Budget::Exact(HolderBudget { quotes: &quotes, total_cap }) };
    accept(request, budget, &consents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consistency_wire_has_no_future_packet_and_cannot_mix_lanes() {
        let parent = Hash64::from_bytes([1; 64]);
        let service = ServiceTemplate {
            start_edges: 5,
            phase_edges: [3; 4],
            first_freeze: 18,
            max_edges: 30,
            freeze_lead_daa: 2,
            rates: [1; 4],
        };
        let coins = [([2; 64], 3), ([4; 64], 5)];
        let fees = [0usize, 1].map(|i| ConsistencyFee {
            purpose: [RecoveryPurpose::Role, RecoveryPurpose::Panel][i],
            dealer: 2,
            sender: 1,
            point: TransactionOutpoint::new(Hash64::from_bytes(coins[i].0), coins[i].1),
            payer: Hash64::from_bytes([9; 64]),
            fee: 7,
            change: 15,
            mass: 18,
            cap: 8,
        });
        let consent = [Consent {
            key: &[1; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
            signature: &[2; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN],
        }];
        for paid in [false, true] {
            let req = BookingRequest {
                role: service,
                funding: Funding { owner: [8; 64], coins: &coins[..1], duties: &[] },
                paid: paid.then_some(PaidRequest {
                    exec: service,
                    panel: service,
                    funding: Funding { owner: [7; 64], coins: &coins[1..], duties: &[] },
                }),
            };
            let rows = &fees[..1 + usize::from(paid)];
            let wire = encode_consistency(parent, &req, rows, 20, &consent).unwrap();
            assert_eq!(authorization_shape(&wire).unwrap(), (parent, Hash64::from_bytes(req.funding.owner), consent.len()));
            assert!(authorization_shape(&wire[..wire.len() - 1]).is_err());
            assert_eq!(fee_inputs(&wire, parent).unwrap(), rows.iter().map(|r| r.point).collect::<Vec<_>>());
            let encoded = decode(&wire, parent, |req, budget, sigs| {
                let Budget::Scoped(rows, cap) = budget else { panic!() };
                encode_consistency(parent, &req, rows, cap, sigs)
            })
            .unwrap();
            assert_eq!(encoded, wire);
            let flag = 8 + 64 + borsh::to_vec(&service).unwrap().len() + 64 + 2 + 68 + 2;
            let start = wire.len() - consent[0].key.len() - consent[0].signature.len() - 2 - rows.len() * 99;
            for (index, byte) in
                [(flag, wire[flag] | 2), (flag, wire[flag] | 8), (start, 0), (start, 3), (start + 1, 4), (start + 2, 4)]
            {
                let mut bad = wire.clone();
                bad[index] = byte;
                assert!(fee_inputs(&bad, parent).is_err());
                assert!(authorization_shape(&bad).is_err());
            }
            assert!(fee_inputs(&wire[..wire.len() - 1], parent).is_err());
            assert!(fee_inputs(&wire, Hash64::default()).is_err());
            let mut bad = wire;
            bad.push(0);
            assert!(fee_inputs(&bad, parent).is_err());
        }
    }

    #[test]
    fn role_and_paid_round_trip_exactly_and_malformed_frames_never_reach_admission() {
        let parent = Hash64::from_bytes([1; 64]);
        let payer = Hash64::from_bytes([2; 64]);
        let service = ServiceTemplate {
            start_edges: 3,
            phase_edges: [2; 4],
            first_freeze: 13,
            max_edges: 22,
            freeze_lead_daa: 2,
            rates: [1, 2, 3, 4],
        };
        let slots = [Slot { start: 40, end: 42, load: [6; 9] }];
        let coins = [([3; 64], 4), ([3; 64], 5)];
        let txs = coins.map(|(id, index)| unsigned(TransactionOutpoint::new(Hash64::from_bytes(id), index), payer, 90, &[7, 8, 9]));
        for mass in [0, 0x1234_5678_abcd_9876u64] {
            txs[0].set_mass(mass);
            let quotes = [0usize, 1].map(|i| HolderQuote {
                reservation: Hash64::from_bytes([10 + i as u8; 64]),
                payer_address: payer,
                packet: &txs[i].payload,
                unsigned: &txs[i],
                fee: 10,
                change: 90,
                cap: 11,
            });
            // Dummy signatures exercise only the framing. Admission verifies them independently.
            let consent = [Consent {
                key: &[1; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
                signature: &[2; crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN],
            }];
            for paid in [false, true] {
                let request = BookingRequest {
                    role: service,
                    funding: Funding { owner: [10; 64], coins: &coins[..1], duties: &slots },
                    paid: paid.then_some(PaidRequest {
                        exec: service,
                        panel: service,
                        funding: Funding { owner: [11; 64], coins: &coins[1..], duties: &[] },
                    }),
                };
                let budget = HolderBudget { quotes: &quotes[..1 + usize::from(paid)], total_cap: 22 };
                let wire = encode(parent, &request, &budget, &consent).unwrap();
                assert_eq!(authorization_shape(&wire).unwrap(), (parent, Hash64::from_bytes(request.funding.owner), consent.len()));
                let mut extra = wire.clone();
                extra.push(0);
                assert!(authorization_shape(&extra).is_err());
                assert_eq!(
                    fee_inputs(&wire, parent).unwrap(),
                    budget.quotes.iter().map(|q| q.unsigned.inputs[0].previous_outpoint).collect::<Vec<_>>()
                );
                assert!(fee_inputs(&wire, payer).is_err());
                let restored = decode(&wire, parent, |req, fees, sigs| {
                    let Budget::Exact(fees) = fees else { panic!() };
                    assert_eq!(req.paid.is_some(), paid);
                    assert_eq!(req.funding.duties, slots);
                    assert_eq!(fees.quotes.len(), budget.quotes.len());
                    for (a, b) in fees.quotes.iter().zip(budget.quotes) {
                        assert_eq!(a.unsigned.mass(), b.unsigned.mass());
                        assert_eq!(a.unsigned, b.unsigned);
                    }
                    encode(parent, &req, &fees, sigs)
                })
                .unwrap();
                assert_eq!(restored, wire);
                let reject =
                    |data: &[u8], tip| assert!(decode::<()>(data, tip, |_, _, _| panic!("invalid frame reached admission")).is_err());
                reject(&wire, payer);
                if mass != 0 {
                    let mut zero = wire.clone();
                    let offset = zero.windows(8).position(|w| w == mass.to_le_bytes()).unwrap();
                    zero[offset..offset + 8].fill(0);
                    reject(&zero, parent);
                }
                for n in [0, 8, 72, wire.len() / 2, wire.len() - 1] {
                    reject(&wire[..n], parent);
                }
                let mut bad = wire.clone();
                let count = TAG.len() + 64 + borsh::to_vec(&service).unwrap().len() + 64;
                bad[count..count + 2].fill(255);
                reject(&bad, parent);
                let mut extra = wire;
                extra.push(0);
                reject(&extra, parent);
            }
        }
    }
}
