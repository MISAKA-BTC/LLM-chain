//! Separate finite consent for pre-draw applications. No existing duty or
//! payment authorization alone grants permission to enroll.
use super::{authority_id, bad, duty_keys::DutyKeyPolicyTermsV1};
use borsh::BorshSerialize;
use kaspa_consensus_core::{
    Hash64,
    mldsa87_primitives::mldsa87_key_id,
    palw_state_v2::{PalwBondKeyV2, palw_operator_id_v2},
};
use libcrux_ml_dsa::ml_dsa_87;
use serde::{Deserialize, Serialize};
use std::io;

pub const FILE: &str = "resident-role-intent-v1.json";
pub const ROLES: [&str; 4] = ["owner", "operator", "worker", "payer"];
const DOMAIN: &[u8] = b"MISAKA/TB1/resident-enrollment/approval/v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct Mandate {
    pub duty_policy: Hash64,
    pub fee_policy: Hash64,
    pub rules: Hash64,
    pub bond: PalwBondKeyV2,
    pub owner: Hash64,
    pub operator: Hash64,
    pub worker: Hash64,
    pub payer: Hash64,
    /// One-based relative to the duty policy's certified initial assignment.
    pub first_successor: u16,
    pub last_successor: u16,
    /// Dedicated fee roots in successor order. Never spend one to stand for election.
    pub key_inputs: Vec<kaspa_consensus_core::tx::TransactionOutpoint>,
    pub maximum_fee_per_join_sompi: u64,
    pub expires_daa: u64,
    /// Optional permission to redistribute a fully signed elected KEY to
    /// a dedicated relay. It never grants an extra payment or a signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[borsh(skip)]
    pub relay_key_fee_cap_sompi: Option<u64>,
    /// Require the same signed continuation, including its local stop latch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[borsh(skip)]
    pub relay_continuation: Option<Hash64>,
    /// Separately authorized recovery from the relay's ordinary accepted
    /// transaction pool, even when no primary outbox copy was received.
    #[serde(default, skip_serializing_if = "disabled")]
    #[borsh(skip)]
    pub recover_pooled_key: bool,
}

fn disabled(value: &bool) -> bool {
    !*value
}

impl Mandate {
    pub fn id(&self) -> io::Result<Hash64> {
        if [
            self.duty_policy,
            self.fee_policy,
            self.rules,
            self.owner,
            self.operator,
            self.worker,
            self.payer,
            self.bond.0.transaction_id,
        ]
        .contains(&Hash64::default())
            || self.owner == self.worker
            || self.first_successor == 0
            || self.last_successor < self.first_successor
            || self.last_successor >= 256
            || matches!(self.expires_daa, 0 | u64::MAX)
            || self.key_inputs.len() != usize::from(self.last_successor - self.first_successor + 1)
            || self
                .key_inputs
                .iter()
                .enumerate()
                .any(|(i, p)| p.transaction_id == Hash64::default() || *p == self.bond.0 || self.key_inputs[..i].contains(p))
            || self.maximum_fee_per_join_sompi == 0
            || self.maximum_fee_per_join_sompi == u64::MAX
            || self.maximum_fee_per_join_sompi.checked_mul(u64::from(self.last_successor - self.first_successor + 1)).is_none()
        {
            return Err(bad("invalid finite enrollment approval"));
        }
        let base = authority_id(b"MISAKA/TB1/resident-enrollment/v1", &borsh::to_vec(self)?);
        match self.relay_key_fee_cap_sompi {
            None if self.recover_pooled_key => Err(bad("pooled KEY recovery requires a signed relay limit")),
            None if self.relay_continuation.is_some() => Err(bad("relay continuation requires an enabled relay")),
            None => Ok(base),
            Some(0 | u64::MAX) => Err(bad("invalid relay fee bound")),
            Some(cap) => {
                let relay =
                    authority_id(b"MISAKA/TB1/resident-enrollment/relay/v1", &borsh::to_vec(&(base, cap, self.relay_continuation))?);
                Ok(if self.recover_pooled_key {
                    authority_id(b"MISAKA/TB1/resident-enrollment/pooled-key/v1", relay.as_byte_slice())
                } else {
                    relay
                })
            }
        }
    }

    pub fn scope(&self, duty: &DutyKeyPolicyTermsV1) -> io::Result<()> {
        self.id()?;
        if !matches!(duty.version, 4..=6)
            || duty.id()? != self.duty_policy
            || self.worker != duty.worker
            || self.owner != duty.owner
            || self.expires_daa <= duty.not_before_daa
            || self.expires_daa > duty.expires_daa
            || self.last_successor > duty.maximum_successor_generations
            || self.last_successor - self.first_successor + 1 > duty.maximum_bindings
        {
            return Err(bad("enrollment exceeds the signed successor mandate"));
        }
        Ok(())
    }

    fn message(&self, role: &str, key: &[u8; 2592]) -> io::Result<Vec<u8>> {
        let index = ROLES.iter().position(|r| *r == role).ok_or_else(|| bad("unknown enrollment role"))?;
        let id = if role == "operator" { palw_operator_id_v2(key) } else { mldsa87_key_id(key) };
        if id != [self.owner, self.operator, self.worker, self.payer][index] {
            return Err(bad("enrollment signer is not the specified principal"));
        }
        Ok(borsh::to_vec(&(self.id()?, index as u8))?)
    }

    pub fn approve(&self, approved: Hash64, role: &str, key: &ml_dsa_87::MLDSA87KeyPair) -> io::Result<Vec<u8>> {
        if self.id()? != approved {
            return Err(bad("different reviewed enrollment mandate"));
        }
        let public = key.verification_key.as_slice();
        let message = self.message(role, public.try_into().map_err(bad)?)?;
        let sig = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &message, DOMAIN, [0; 32]).map_err(|_| bad("enrollment approval failed"))?;
        Ok([public, sig.as_slice()].concat())
    }

    pub fn verify(&self, role: &str, bytes: &[u8]) -> io::Result<()> {
        let (key, sig) = bytes.split_first_chunk::<2592>().ok_or_else(|| bad("short enrollment approval"))?;
        let message = self.message(role, key)?;
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(
            &ml_dsa_87::MLDSA87VerificationKey::new(*key),
            &message,
            DOMAIN,
            &ml_dsa_87::MLDSA87Signature::new(sig.try_into().map_err(bad)?),
        )
        .map_err(|_| bad("invalid enrollment approval"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::tx::TransactionOutpoint;
    #[test]
    fn same_key_still_requires_distinct_roles_and_exact_limits() {
        let id = Hash64::from_u64_word;
        let key = ml_dsa_87::generate_key_pair([27; 32]);
        let pk = key.verification_key.as_slice();
        let mut m = Mandate {
            duty_policy: id(1),
            fee_policy: id(2),
            rules: id(3),
            bond: PalwBondKeyV2(TransactionOutpoint::new(id(4), 1)),
            owner: mldsa87_key_id(pk),
            operator: palw_operator_id_v2(pk),
            worker: id(5),
            payer: id(6),
            first_successor: 2,
            last_successor: 5,
            key_inputs: (0..4).map(|n| TransactionOutpoint::new(id(8), n)).collect(),
            maximum_fee_per_join_sompi: 12,
            expires_daa: 500,
            relay_key_fee_cap_sompi: None,
            relay_continuation: None,
            recover_pooled_key: false,
        };
        let approved = m.id().unwrap();
        let sig = m.approve(approved, "operator", &key).unwrap();
        m.verify("operator", &sig).unwrap();
        assert!(m.verify("owner", &sig).is_err());
        assert!(m.approve(approved, "worker", &key).is_err());
        assert_eq!(approved, authority_id(b"MISAKA/TB1/resident-enrollment/v1", &borsh::to_vec(&m).unwrap()));
        let previous = serde_json::to_value(&m).unwrap();
        assert!(previous.get("recover_pooled_key").is_none());
        assert_eq!(serde_json::from_value::<Mandate>(previous).unwrap().id().unwrap(), approved);
        m.recover_pooled_key = true;
        assert!(m.id().is_err());
        m.recover_pooled_key = false;
        m.relay_key_fee_cap_sompi = Some(0);
        assert!(m.id().is_err());
        m.relay_key_fee_cap_sompi = Some(12);
        assert!(m.verify("operator", &sig).is_err());
        let enabled = m.approve(m.id().unwrap(), "operator", &key).unwrap();
        let previous_relay =
            authority_id(b"MISAKA/TB1/resident-enrollment/relay/v1", &borsh::to_vec(&(approved, 12u64, None::<Hash64>)).unwrap());
        assert_eq!(m.id().unwrap(), previous_relay);
        m.recover_pooled_key = true;
        assert_ne!(m.id().unwrap(), previous_relay);
        assert!(m.verify("operator", &enabled).is_err());
        let pooled = m.approve(m.id().unwrap(), "operator", &key).unwrap();
        m.verify("operator", &pooled).unwrap();
        m.recover_pooled_key = false;
        assert!(m.verify("operator", &pooled).is_err());
        m.relay_continuation = Some(id(99));
        assert!(m.verify("operator", &enabled).is_err());
        m.relay_continuation = None;
        m.relay_key_fee_cap_sompi = Some(13);
        assert!(m.verify("operator", &enabled).is_err());
        m.relay_key_fee_cap_sompi = None;
        m.key_inputs.swap(0, 1);
        assert!(m.verify("operator", &sig).is_err());
        m.key_inputs.swap(0, 1);
        m.last_successor += 1;
        m.key_inputs.push(TransactionOutpoint::new(id(8), 4));
        assert!(m.verify("operator", &sig).is_err());
        assert!(m.approve(approved, "operator", &key).is_err());
        m.maximum_fee_per_join_sompi = u64::MAX - 1;
        assert!(m.id().is_err());
        m.first_successor = 0;
        assert!(m.id().is_err());
    }
}
