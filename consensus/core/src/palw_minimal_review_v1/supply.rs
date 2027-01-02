//! Explicit bounded initial publication under the Original's four roots.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinimalSupplyPolicyV1 {
    pub version: u16,
    pub probe_rule: Hash64,
    pub probes_per_tree: u16,
    pub startup_timeout_ms: u64,
    pub max_probe_bytes: u64,
    pub max_probe_fee_sompi: u64,
    pub max_simultaneous_probes: u16,
}
pub fn probe_rule_id() -> Hash64 {
    digest(b"MISAKA/PALW/MinimalGC2/supply-probe-rule/v1", &1u16)
}
impl MinimalSupplyPolicyV1 {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != VERSION
            || self.probe_rule != probe_rule_id()
            || self.probes_per_tree == 0
            || self.probes_per_tree > 4
            || self.startup_timeout_ms == 0
            || self.startup_timeout_ms == u64::MAX
            || self.max_probe_bytes == 0
            || self.max_probe_bytes == u64::MAX
            || self.max_probe_fee_sompi == 0
            || self.max_probe_fee_sompi == u64::MAX
            || self.max_simultaneous_probes == 0
            || self.max_simultaneous_probes > self.probes_per_tree * 4
        {
            return Err("initial supply requires explicit bounded four-root probes, native clock, bytes and fees");
        }
        Ok(())
    }
}
/// Deterministic set sampled after the immutable Original, from the independent
/// Gate C certificate and exact dual approval. Duplicate indices collapse; no
/// issuer may silently choose an easier coordinate or its own seed.
pub fn probe_coordinates(
    policy: &MinimalSupplyPolicyV1,
    original_admission: Hash64,
    gate_c_seed: [u8; 32],
    counts: [u64; 4],
) -> io::Result<Vec<crate::palw_tb1::panel_material::PublicOpening>> {
    use crate::{palw_qf1::TreeKind, palw_tb1::panel_material::PublicOpening};
    policy.validate().map_err(invalid)?;
    if original_admission == Hash64::default() || counts.contains(&0) {
        return Err(invalid("probe source has no Original counts or native seed"));
    }
    let mut out = Vec::new();
    for (slot, tree) in [TreeKind::Input, TreeKind::Answer, TreeKind::Readout, TreeKind::Trace].into_iter().enumerate() {
        let mut indices = std::collections::BTreeSet::new();
        for n in 0..policy.probes_per_tree {
            let hash = digest(
                b"MISAKA/PALW/MinimalGC2/supply-coordinate/v1",
                &(policy.probe_rule, original_admission, gate_c_seed, tree as u8, n),
            );
            let index = u64::from_be_bytes(hash.as_byte_slice()[..8].try_into().expect("fixed hash prefix")) % counts[slot];
            indices.insert(index);
        }
        out.extend(indices.into_iter().map(|index| PublicOpening { tree, index, tile: None }));
    }
    Ok(out)
}
crate::palw_native_resource_v1::native_struct!(MinimalSupplyPolicyV1;version,probe_rule,probes_per_tree,startup_timeout_ms,max_probe_bytes,max_probe_fee_sompi,max_simultaneous_probes);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalSupplyPolicyV1;u16,Hash64,u16,u64,u64,u64,u16);

#[cfg(test)]
mod tests {
    use super::*;
    fn policy() -> MinimalSupplyPolicyV1 {
        MinimalSupplyPolicyV1 {
            version: VERSION,
            probe_rule: probe_rule_id(),
            probes_per_tree: 4,
            startup_timeout_ms: 10_000,
            max_probe_bytes: 100_000,
            max_probe_fee_sompi: 1_000,
            max_simultaneous_probes: 4,
        }
    }
    #[test]
    fn all_four_actual_tree_bounds_are_covered_without_duplicate_coordinates() {
        let p = policy();
        let claim = Hash64::from_u64_word(1);
        let counts = [1, 2, 3, u64::MAX];
        let positions = probe_coordinates(&p, claim, [9; 32], counts).unwrap();
        assert_eq!(positions, probe_coordinates(&p, claim, [9; 32], counts).unwrap());
        for slot in 0..4 {
            let chosen: Vec<_> = positions.iter().filter(|v| v.tree as usize == slot + 1).collect();
            assert!(!chosen.is_empty() && chosen.len() <= 4);
            assert!(chosen.iter().all(|v| v.index < counts[slot] && v.tile.is_none()));
            assert!(chosen.windows(2).all(|v| v[0].index < v[1].index));
        }
        assert_eq!(probe_coordinates(&p, claim, [9; 32], [1; 4]).unwrap().len(), 4);
        assert!(probe_coordinates(&p, claim, [9; 32], [1, 1, 0, 1]).is_err());
        assert!(probe_coordinates(&p, Hash64::default(), [9; 32], [1; 4]).is_err());
    }
    #[test]
    fn startup_has_no_unbounded_policy_fallback() {
        let p = policy();
        for bad in [
            MinimalSupplyPolicyV1 { startup_timeout_ms: 0, ..p },
            MinimalSupplyPolicyV1 { startup_timeout_ms: u64::MAX, ..p },
            MinimalSupplyPolicyV1 { max_probe_bytes: u64::MAX, ..p },
            MinimalSupplyPolicyV1 { max_probe_fee_sompi: 0, ..p },
            MinimalSupplyPolicyV1 { max_simultaneous_probes: 0, ..p },
            MinimalSupplyPolicyV1 { probes_per_tree: 5, ..p },
            MinimalSupplyPolicyV1 { probe_rule: Hash64::from_u64_word(99), ..p },
        ] {
            assert!(bad.validate().is_err());
        }
    }
}
