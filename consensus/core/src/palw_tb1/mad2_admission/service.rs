//! A purpose-separated roster authorization for a future private MOE3 service
//! period. Slot order fixes the remainder order and each seat's payout key.
use super::super::{mad2_authority::AdmissionAuthorityReceipt, mad2_quorum::{Witness, verify_rows}};
use crate::{Hash64, tx::Transaction};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"MOE3BFT1";
pub const DOMAIN: &[u8] = b"MISAKA/private/MOE3/BFT-service-period/v1";
pub const PERIOD_DAA: u64 = 64;
const MAX_SEATS: usize = 64;

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Plan {
    pub parent: Hash64,
    pub period: u64,
    pub payees: Vec<Hash64>,
}

impl Plan {
    pub fn message(&self, network: [u8; 64], authority: AdmissionAuthorityReceipt) -> [u8; 64] {
        Sha3_512::new().chain_update(DOMAIN).chain_update(network)
            .chain_update(borsh::to_vec(&(authority, self)).expect("service plan serializes")).finalize().into()
    }

    pub fn verify(txs: &[Transaction], network: [u8; 64], authority: AdmissionAuthorityReceipt,
        parent: Hash64, daa: u64,
    ) -> Option<(Self, [u8; 64])> {
        let mut bytes = super::carrier(txs, TAG)?;
        let p = Hash64::deserialize(&mut bytes).ok()?;
        let period = u64::deserialize(&mut bytes).ok()?;
        let seats = u32::deserialize(&mut bytes).ok()? as usize;
        if p != parent || (daa / PERIOD_DAA).checked_add(1)? != period || !(1..=MAX_SEATS).contains(&seats) {
            return None;
        }
        let mut payees = Vec::with_capacity(seats);
        for _ in 0..seats {
            let key = Hash64::deserialize(&mut bytes).ok()?;
            if key == Hash64::default() { return None; }
            payees.push(key);
        }
        let witness = Witness::decode(bytes)?;
        if seats != (witness.f as usize).checked_mul(3)?.checked_add(1)? { return None; }
        let (anchor, yes, rows) = witness.ballot_rows(network, authority)?;
        if anchor != parent || yes != 1 { return None; }
        let plan = Self { parent, period, payees };
        let marker = verify_rows(&witness, rows, plan.message(network, authority), DOMAIN, b"MISAKA/private/MOE3/BFT-service-quorum/v1")?;
        Some((plan, marker))
    }

    pub fn payments(&self, total: u64) -> impl Iterator<Item = (Hash64, u64)> + '_ {
        let seats = self.payees.len() as u64;
        self.payees.iter().enumerate().map(move |(i, &key)| {
            (key, total / seats + u64::from((i as u64) < total % seats))
        })
    }
}
