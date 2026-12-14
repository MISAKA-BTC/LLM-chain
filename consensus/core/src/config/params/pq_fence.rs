//! T12 PQ transition checks (RFC-0020 §12.7). The proposed profile is not a
//! network preset. This verifier neither mutates Params nor authorizes rollout.
//! All roots must come from the authenticated selected-parent view, never RPC
//! fields supplied by a transaction or the activation descriptor itself.
use crate::{
    Hash64,
    config::{genesis::PALW_T12_GENESIS, params::Params},
    network::{NetworkId, NetworkType},
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_gc2::capacity_v1::CapacityAnchorV1,
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::Hash;
use sha3::{Digest, Sha3_512};

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct ParentInventoryV1 {
    pub anchor: CapacityAnchorV1,
    pub utxo_commitment: Hash64,
    pub evm_commitment: Hash64,
    pub prior_policy: Hash64,
    pub owner_registry: Hash64,
    pub key_generations: Hash64,
    pub migration: Hash64,
    pub frozen_assets: Hash64,
    pub outstanding_contracts: Hash64,
    pub audited_code: Hash64,
    pub recovery_roster: Hash64,
    pub emergency_plan: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct PqFenceV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub activation_daa: u64,
    pub parent: ParentInventoryV1,
    pub prior_params: Hash,
    pub prior_schedule: Hash,
    pub next_params: Hash,
    pub next_schedule: Hash,
    pub next_policy: Hash64,
    pub suite_set: Hash64,
    pub policy_generation: u64,
    pub recovery_generation: u64,
}

// The digest is distinct from the two Params IDs and from per-platform
// distribution hashes. Do not put this digest back into its own preimage.
#[derive(Debug)]
pub struct CheckedFence {
    at: u64,
    parent: ParentInventoryV1,
    id: Hash64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Phase {
    Historical,
    Cross(Hash64),
    Continued,
}

/// Lower bounds only. These do not reserve any capacity or include headers,
/// fee inputs, public keys, competing work, or verification cost.
#[derive(Debug, PartialEq, Eq)]
pub struct QuorumCost {
    pub quorum: u64,
    pub dual_signature_bytes: u64,
    pub dual_byte_mass: u64,
    pub freeze_carrier_bytes: u64,
}

pub fn quorum_cost(seats: usize, mass_per_byte: u64) -> Option<QuorumCost> {
    if !(4..=64).contains(&seats) || (seats - 1) % 3 != 0 || mass_per_byte == 0 {
        return None;
    }
    let quorum = 2 * ((seats as u64 - 1) / 3) + 1;
    let dual_signature_bytes = quorum.checked_mul(misaka_pq_auth::account::SIGNATURE_PAIR_BYTES as u64)?;
    Some(QuorumCost {
        quorum,
        dual_signature_bytes,
        dual_byte_mass: dual_signature_bytes.checked_mul(mass_per_byte)?,
        freeze_carrier_bytes: 16 + quorum * (1 + 29_792),
    })
}

fn roster_id(generation: u64, keys: &[[u8; 64]]) -> Hash64 {
    let mut digest = Sha3_512::new();
    digest.update(b"MISAKA/testnet-12/pq-recovery-roster/v1");
    digest.update(generation.to_le_bytes());
    digest.update((keys.len() as u64).to_le_bytes());
    for key in keys {
        digest.update(key);
    }
    Hash64::from_bytes(digest.finalize().into())
}

impl PqFenceV1 {
    /// Candidate digest only. The expected digest must be pinned separately.
    pub fn id(&self) -> Result<Hash64, &'static str> {
        let bytes = borsh::to_vec(self).map_err(|_| "invalid T12 PQ descriptor")?;
        Ok(Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/testnet-12/pq-fence/v1").chain_update(bytes).finalize().into()))
    }

    /// Check the exact prior and target profiles, including every unrelated
    /// consensus setting. A GC2 or MAD2 cut cannot be bundled with this one.
    pub fn check(&self, prior: &Params, next: &Params, approved_id: Hash64) -> Result<CheckedFence, &'static str> {
        let at = self.activation_daa;
        let p = self.parent;
        let a = p.anchor;
        if self.version != 1
            || prior.net != NetworkId::with_suffix(NetworkType::Testnet, 12)
            || prior.is_paid_devnet()
            || next.is_paid_devnet()
            || self.genesis != PALW_T12_GENESIS.hash
            || prior.genesis.hash != self.genesis
            || next.genesis.hash != self.genesis
            || prior.net != next.net
            || self.network != palw_network_domain_v2_for(b"testnet-12", Some(self.genesis))
        {
            return Err("wrong T12 PQ version, network or genesis");
        }
        if at == u64::MAX
            || a.daa_score >= at
            || a.blue_score == u64::MAX
            || !prior.is_pq_active(a.daa_score)
            || !prior.is_evm_active(a.daa_score)
            || prior.evm_pq_launch.is_some()
            || prior.fence_schedule_v1().contains(&at)
            || prior.palw_annual_catalog_activations_v1().contains(&at)
            || prior.palw_fences_v1().iter().any(|(_, f)| f.is_some_and(|f| f.daa_score() == at))
        {
            return Err("invalid or overlapping T12 PQ boundary");
        }
        if [
            a.block,
            a.palw_state,
            p.utxo_commitment,
            p.evm_commitment,
            p.prior_policy,
            p.owner_registry,
            p.key_generations,
            p.migration,
            p.frozen_assets,
            p.outstanding_contracts,
            p.audited_code,
            p.recovery_roster,
            p.emergency_plan,
            self.next_policy,
            self.suite_set,
        ]
        .contains(&Hash64::default())
            || p.prior_policy == self.next_policy
        {
            return Err("missing T12 PQ inventory or unchanged policy");
        }
        let profile = next.evm_pq_launch.ok_or("missing target PQ rules")?;
        profile.validate_pins()?;
        if roster_id(profile.recovery_generation, profile.recovery_roster) != p.recovery_roster {
            return Err("recovery roster does not match the enrollment snapshot");
        }
        let cost = quorum_cost(profile.recovery_roster.len(), next.mass_per_tx_byte).ok_or("invalid PQ quorum cost")?;
        if cost.freeze_carrier_bytes.checked_mul(next.mass_per_tx_byte).is_none_or(|m| m >= next.max_block_mass) {
            return Err("existing freeze carrier exceeds byte budget");
        }
        let mut expected = prior.clone();
        expected.evm_pq_launch = Some(profile);
        if profile.activation_daa != at
            || profile.recovery_generation != self.recovery_generation
            || self.policy_generation == u64::MAX
            || self.recovery_generation == u64::MAX
            || prior.consensus_params_id() != self.prior_params
            || prior.consensus_schedule_id() != self.prior_schedule
            || next.consensus_params_id() != self.next_params
            || next.consensus_schedule_id() != self.next_schedule
            || self.prior_params == self.next_params
            || self.prior_schedule == self.next_schedule
            || expected.consensus_params_id() != self.next_params
            || expected.consensus_schedule_id() != self.next_schedule
        {
            return Err("T12 PQ predecessor or target mismatch");
        }
        let id = self.id()?;
        if id != approved_id {
            return Err("PQ fence differs from the independently pinned descriptor");
        }
        Ok(CheckedFence { at, parent: p, id })
    }
}

impl CheckedFence {
    /// Evaluate each branch independently. The receipt belongs in reversible
    /// state. An activation observed on a detached branch is never sufficient.
    pub fn phase(&self, parent: &ParentInventoryV1, parent_receipt: Option<Hash64>, child_daa: u64) -> Result<Phase, &'static str> {
        let old = parent.anchor.daa_score;
        if child_daa < old || child_daa == u64::MAX {
            return Err("invalid child DAA");
        }
        if old >= self.at {
            return (parent_receipt == Some(self.id)).then_some(Phase::Continued).ok_or("wrong or missing parent PQ receipt");
        }
        if parent_receipt.is_some() {
            return Err("premature PQ receipt");
        }
        if child_daa < self.at {
            return Ok(Phase::Historical);
        }
        if *parent != self.parent {
            return Err("PQ adoption parent or inventory changed");
        }
        Ok(Phase::Cross(self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::params::palw_t12_shipped_params, pq_accounts::LaunchRules};

    #[test]
    fn pq_quorum_cost_uses_real_pair_sizes_and_fails_on_overflow() {
        let p = palw_t12_shipped_params();
        let c = quorum_cost(4, p.mass_per_tx_byte).unwrap();
        assert_eq!((c.quorum, c.dual_signature_bytes, c.freeze_carrier_bytes), (3, 103257, 89395));
        assert_eq!(quorum_cost(7, 1).unwrap().dual_signature_bytes, 172095);
        assert!(quorum_cost(5, 1).is_none());
        assert!(quorum_cost(4, u64::MAX).is_none());
        eprintln!("T12 preset: byte mass {} / {} before non-signature costs", c.dual_byte_mass, p.max_block_mass);
    }

    fn fixture() -> (PqFenceV1, Params, Params) {
        let prior = palw_t12_shipped_params();
        let at = 9_000_013;
        let mut next = prior.clone();
        next.evm_pq_launch = Some(LaunchRules {
            activation_daa: at,
            slh_verify_gas: 100.try_into().unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 1,
        });
        let h = Hash64::from_u64_word;
        let stage = PqFenceV1 {
            version: 1,
            network: palw_network_domain_v2_for(b"testnet-12", Some(prior.genesis.hash)),
            genesis: prior.genesis.hash,
            activation_daa: at,
            parent: ParentInventoryV1 {
                anchor: CapacityAnchorV1 { block: h(1), daa_score: at - 1, blue_score: 8, palw_state: h(2) },
                utxo_commitment: h(3),
                evm_commitment: h(4),
                prior_policy: h(5),
                owner_registry: h(6),
                key_generations: h(22),
                migration: h(7),
                frozen_assets: h(8),
                outstanding_contracts: h(9),
                audited_code: h(10),
                recovery_roster: roster_id(1, next.evm_pq_launch.unwrap().recovery_roster),
                emergency_plan: h(12),
            },
            prior_params: prior.consensus_params_id(),
            prior_schedule: prior.consensus_schedule_id(),
            next_params: next.consensus_params_id(),
            next_schedule: next.consensus_schedule_id(),
            next_policy: h(13),
            suite_set: h(14),
            policy_generation: 1,
            recovery_generation: 1,
        };
        (stage, prior, next)
    }

    #[test]
    fn pq_fence_rechecks_parent_on_each_crossing_and_rejects_foreign_receipts() {
        let (stage, prior, next) = fixture();
        let at = stage.activation_daa;
        let c = stage.check(&prior, &next, stage.id().unwrap()).unwrap();
        let p = stage.parent;
        assert_eq!(c.phase(&p, None, at - 1), Ok(Phase::Historical));
        let Phase::Cross(id) = c.phase(&p, None, at).unwrap() else { panic!() };
        assert_eq!(c.phase(&p, None, at + 1), Ok(Phase::Cross(id)));
        assert!(c.phase(&p, Some(id), at).is_err());
        let mut post = p;
        post.anchor.daa_score = at;
        post.anchor.block = Hash64::from_u64_word(16);
        assert_eq!(c.phase(&post, Some(id), at + 1), Ok(Phase::Continued));
        assert!(c.phase(&post, None, at + 1).is_err());
        assert!(c.phase(&post, Some(stage.genesis), at + 1).is_err());
        assert!(c.phase(&post, Some(id), at - 1).is_err());
        let mut detached = p;
        detached.anchor.block = post.anchor.block;
        assert!(c.phase(&detached, None, at).is_err());
        let mut changed = p;
        changed.migration = p.owner_registry;
        assert!(c.phase(&changed, None, at).is_err());
        let bytes = borsh::to_vec(&stage).unwrap();
        let replay: PqFenceV1 = borsh::from_slice(&bytes).unwrap();
        assert_eq!(replay.check(&prior, &next, id).unwrap().phase(&p, None, at), Ok(Phase::Cross(id)));
        assert!(borsh::from_slice::<PqFenceV1>(&bytes[..bytes.len() - 1]).is_err());
        assert_eq!(palw_t12_shipped_params().consensus_params_id(), stage.prior_params);
    }

    #[test]
    fn pq_fence_rejects_cross_profile_changes_and_incomplete_inventory() {
        let (s, prior, mut next) = fixture();
        let zero = Hash64::default();
        for bad in [
            PqFenceV1 { version: 2, ..s },
            PqFenceV1 { genesis: zero, ..s },
            PqFenceV1 { network: zero, ..s },
            PqFenceV1 { activation_daa: u64::MAX, ..s },
            PqFenceV1 { activation_daa: s.parent.anchor.daa_score, ..s },
            PqFenceV1 { prior_params: s.next_params, ..s },
            PqFenceV1 { next_schedule: s.prior_schedule, ..s },
            PqFenceV1 { suite_set: zero, ..s },
            PqFenceV1 { recovery_generation: 2, ..s },
            PqFenceV1 { parent: ParentInventoryV1 { emergency_plan: zero, ..s.parent }, ..s },
            PqFenceV1 { parent: ParentInventoryV1 { frozen_assets: zero, ..s.parent }, ..s },
        ] {
            assert!(bad.check(&prior, &next, bad.id().unwrap()).is_err());
        }
        assert!(s.check(&prior, &prior, s.id().unwrap()).is_err());
        let foreign = PqFenceV1 { policy_generation: 3, ..s };
        assert!(foreign.check(&prior, &next, s.id().unwrap()).is_err());
        next.mass_per_tx_byte += 1;
        let changed = PqFenceV1 { next_params: next.consensus_params_id(), ..s };
        assert!(changed.check(&prior, &next, changed.id().unwrap()).is_err());
    }
}
