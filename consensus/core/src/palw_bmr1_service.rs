//! Service-period preimage for a public BMR1 network. The period length and
//! the roster that may approve the payees come from the selected network.
use crate::{
    Hash64,
    palw_bmr1_consent::Policy,
    palw_tb1::{
        mad2_admission::service::{AuthorizedPlan, Plan, TAG},
        mad2_authority::{AdmissionAuthorityReceipt, roster_marker},
        mad2_quorum::Witness,
        panel_reply_carrier::PANEL_REPLY_KEY_BYTES,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use borsh::BorshDeserialize;
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const DOMAIN: &[u8] = b"MISAKA/MOE3/BFT/service/v2";
pub fn message(network: [u8; 64], policy: Policy, authority: AdmissionAuthorityReceipt, plan: &Plan) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(DOMAIN)
        .chain_update(network)
        .chain_update(policy.id().as_bytes())
        .chain_update(borsh::to_vec(&(authority, plan)).expect("bounded service plan"))
        .finalize()
        .into()
}

pub fn verify(
    txs: &[Transaction],
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    parent: Hash64,
    daa: u64,
    policy: Policy,
) -> Option<(Plan, [u8; 64])> {
    verify_authorized(txs, network, authority, parent, daa, policy).map(|(authorized, marker)| (authorized.plan, marker))
}

pub(crate) fn verify_authorized(
    txs: &[Transaction],
    network: [u8; 64],
    authority: AdmissionAuthorityReceipt,
    parent: Hash64,
    daa: u64,
    policy: Policy,
) -> Option<(AuthorizedPlan, [u8; 64])> {
    let mut rows =
        txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).filter_map(|tx| tx.payload.strip_prefix(TAG));
    let mut bytes = rows.next()?;
    if rows.next().is_some() || Hash64::deserialize(&mut bytes).ok()? != parent {
        return None;
    }
    let period = u64::deserialize(&mut bytes).ok()?;
    let seats = u32::deserialize(&mut bytes).ok()? as usize;
    if !(1..=64).contains(&seats) || Some(period) != policy.period(daa)?.checked_add(1) {
        return None;
    }
    let mut payees = Vec::with_capacity(seats);
    for _ in 0..seats {
        let payee = Hash64::deserialize(&mut bytes).ok()?;
        if payee == Hash64::default() {
            return None;
        }
        payees.push(payee);
    }
    let plan = Plan { parent, period, payees };
    let witness = Witness::decode(bytes)?;
    let keys = witness.keys.chunks_exact(PANEL_REPLY_KEY_BYTES);
    if keys.len() != seats || roster_marker(network, witness.epoch, witness.f, keys) != authority.marker {
        return None;
    }
    let (anchor, rest) = witness.quorum.split_first_chunk::<64>()?;
    let (&yes, sigs) = rest.split_first()?;
    if Hash64::from_bytes(*anchor) != parent || yes != 1 {
        return None;
    }
    let rows = sigs.chunks_exact(4 + crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN);
    if !rows.remainder().is_empty() || !(seats.checked_sub(witness.f as usize)?..=seats).contains(&rows.len()) {
        return None;
    }
    let msg = message(network, policy, authority, &plan);
    let mut marker = Sha3_512::new().chain_update(b"MISAKA/MOE3/BFT/service-quorum/v2").chain_update(msg);
    let mut previous = None;
    for row in rows {
        let (index, signature) = row.split_first_chunk()?;
        let index = u32::from_be_bytes(*index) as usize;
        if index >= seats || previous.is_some_and(|last| last >= index) {
            return None;
        }
        let key = MLDSA87VerificationKey::new(*witness.keys.get(index * PANEL_REPLY_KEY_BYTES..)?.first_chunk()?);
        misaka_pq_auth::ml87::verify(&key, &msg, DOMAIN, &MLDSA87Signature::new(signature.try_into().ok()?)).ok()?;
        marker.update(row);
        previous = Some(index);
    }
    Some((AuthorizedPlan { plan, authority, witness: bytes.to_vec() }, marker.finalize().into()))
}
