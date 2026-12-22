//! Isolated selected-edge admission. The carrier publishes the signed
//! preimages, never a caller-chosen state delta or authenticated book.
use super::{CheckedBooking, invalid, verify_at_parent};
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
                fees::{HolderBudget, HolderQuote},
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
    out.push(u8::from(request.paid.is_some()));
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
            || *q.unsigned != unsigned(point, q.payer_address, q.change, q.packet)
        {
            return Err(invalid());
        }
        out.extend(q.payer_address.as_bytes());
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
    let mut bytes = tx.payload.strip_prefix(TAG).ok_or_else(invalid)?;
    if Hash64::from_bytes(*take(&mut bytes)?) != state.last_point().ok_or_else(invalid)?.block {
        return Err(invalid());
    }
    let role = ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?;
    let batch = Batch::read(&mut bytes)?;
    let paid = match *take::<1>(&mut bytes)? {
        [0] => None,
        [1] => Some((
            ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?,
            ServiceTemplate::deserialize(&mut bytes).map_err(|_| invalid())?,
            Batch::read(&mut bytes)?,
        )),
        _ => return Err(invalid()),
    };
    let total_cap = u64::from_le_bytes(*take(&mut bytes)?);
    let mut packets = Vec::new();
    for batch in std::iter::once(&batch).chain(paid.iter().map(|p| &p.2)) {
        for &(id, index) in &batch.coins {
            if packets.len() >= MAX_COINS {
                return Err(invalid());
            }
            let payer = Hash64::from_bytes(*take(&mut bytes)?);
            let (fee, change, cap, len): (u64, u64, u64, u32) = BorshDeserialize::deserialize(&mut bytes).map_err(|_| invalid())?;
            let (packet, rest) = bytes.split_at_checked(len as usize).ok_or_else(invalid)?;
            if packet.is_empty() {
                return Err(invalid());
            }
            bytes = rest;
            let point = TransactionOutpoint::new(Hash64::from_bytes(id), index);
            packets.push((Hash64::from_bytes(batch.owner), payer, fee, change, cap, unsigned(point, payer, change, packet)));
        }
    }
    let n = count(
        &mut bytes,
        packets.len(),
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
    verify_at_parent(
        state,
        params,
        history,
        Hash64::from_bytes(batch.owner),
        context,
        request,
        HolderBudget { quotes: &quotes, total_cap },
        &consents,
        available,
    )
}
