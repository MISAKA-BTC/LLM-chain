//! Union all authenticated historical links. Retirement or key/group rotation
//! changes future availability, never erases an already declared relationship.
use super::{NativeOperatorRegistrationV1, PalwBondKeyV2};
use crate::{Hash64, palw_minimal_review_v1::digest};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct KnownControl {
    parent: BTreeMap<Hash64, Hash64>,
}
fn node(domain: &[u8], bytes: &[u8]) -> Hash64 {
    digest(b"MISAKA/PALW/MinimalGC2/control-node/v2", &(domain, bytes))
}
fn operator(id: Hash64) -> Hash64 {
    node(b"operator", id.as_byte_slice())
}
impl KnownControl {
    pub fn from_history(rows: &[NativeOperatorRegistrationV1]) -> Self {
        let mut out = Self::default();
        for row in rows {
            let b = &row.body;
            out.bind_bond(b.bond, b.operator_id, &row.bond_key);
            let owner = operator(b.operator_id);
            for link in [
                node(b"signing-key", &b.operator_pubkey),
                node(b"signing-key", &b.worker_key),
                node(b"declared-control-group", b.control_group.as_byte_slice()),
            ] {
                out.join(owner, link);
            }
        }
        out
    }
    pub fn bind_bond(&mut self, bond: PalwBondKeyV2, id: Hash64, key: &[u8]) {
        let owner = operator(id);
        self.join(owner, node(b"bond", &borsh::to_vec(&bond).expect("fixed Bond key")));
        self.join(owner, node(b"signing-key", key));
    }
    fn root(&mut self, id: Hash64) -> Hash64 {
        let mut current = id;
        while let Some(next) = self.parent.get(&current) {
            if *next == current {
                break;
            }
            current = *next;
        }
        let root = current;
        let mut current = id;
        while let Some(next) = self.parent.insert(current, root) {
            if next == current || next == root {
                break;
            }
            current = next;
        }
        root
    }
    fn join(&mut self, a: Hash64, b: Hash64) {
        let a = self.root(a);
        let b = self.root(b);
        let (small, big) = if a < b { (a, b) } else { (b, a) };
        self.parent.insert(big, small);
        self.parent.insert(small, small);
    }
    pub fn control_group(&mut self, id: Hash64) -> Hash64 {
        let root = self.root(operator(id));
        digest(b"MISAKA/PALW/MinimalGC2/known-control-component/v2", &root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    #[test]
    fn known_component_is_transitive_and_order_independent() {
        let mut a = KnownControl::default();
        let mut b = KnownControl::default();
        for (x, y) in [(operator(id(1)), operator(id(2))), (operator(id(3)), operator(id(2)))] {
            a.join(x, y);
        }
        for (x, y) in [(operator(id(3)), operator(id(2))), (operator(id(2)), operator(id(1)))] {
            b.join(x, y);
        }
        assert_eq!(a.control_group(id(1)), a.control_group(id(3)));
        assert_eq!(a.control_group(id(2)), b.control_group(id(2)));
        assert_ne!(a.control_group(id(1)), a.control_group(id(4)));
    }
    #[test]
    fn entity_types_cannot_alias_by_reusing_digest_bytes() {
        assert_ne!(node(b"operator", id(1).as_byte_slice()), node(b"declared-control-group", id(1).as_byte_slice()));
        assert_ne!(node(b"signing-key", id(1).as_byte_slice()), node(b"bond", id(1).as_byte_slice()));
    }
    #[test]
    fn new_links_never_split_an_old_component() {
        let mut links = KnownControl::default();
        links.join(operator(id(1)), operator(id(2)));
        let frozen = links.control_group(id(1));
        links.join(operator(id(2)), operator(id(3)));
        assert_eq!(links.control_group(id(1)), links.control_group(id(2)));
        assert_eq!(links.control_group(id(1)), links.control_group(id(3)));
        let mut historical = KnownControl::default();
        historical.join(operator(id(1)), operator(id(2)));
        assert_eq!(historical.control_group(id(1)), frozen);
    }
}
