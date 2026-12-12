//! Local routing of simultaneous Original4 carriers. No authority is derived
//! from a routing hint. The template still authenticates every selected row.
use super::*;
use crate::palw_tb1::fast_court_consent;
use std::{collections::BTreeMap, sync::Arc};

fn hint(tx: &Transaction) -> Option<(Hash64, Option<Hash64>)> {
    use OriginalTemplateRole::*;
    match local_original_template_role(tx)? {
        Original => Some((Qf1OriginalCarrier::decode(&tx.payload).ok()?.gc2?.binding.original, None)),
        Reference => Some((Moe2AwardReference::from_transactions([tx]).ok()?.claim, None)),
        Producer | Supplier => {
            let terms = fast_court_consent::original_template_terms(&tx.payload)?;
            Some((terms.claim, Some(terms.registration)))
        }
    }
}

#[derive(Default)]
struct Group {
    indices: [Vec<usize>; 4],
    registration: Option<Hash64>,
    ambiguous: bool,
}

/// Keep the original scan, output and authentication bounds. A position
/// within each role's independent arrival order is not a shared Claim ID.
pub fn shortlist_originals(rows: [Vec<Arc<Transaction>>; 4], turn: u64) -> Vec<Arc<Transaction>> {
    if rows.iter().any(|role| role.is_empty() || role.len() > MAX_SCAN_PER_ROLE) {
        return Vec::new();
    }
    let ordinary = || rows.iter().flat_map(|role| role.iter().take(MAX_ROWS_PER_ROLE).cloned()).collect();
    if rows.iter().all(|role| role.len() <= MAX_ROWS_PER_ROLE) {
        return ordinary();
    }

    let mut groups = BTreeMap::<Hash64, Group>::new();
    let mut order = Vec::new();
    let mut mixed = false;
    for (role, members) in rows.iter().enumerate() {
        for (index, tx) in members.iter().enumerate() {
            let Some((claim, registration)) = hint(tx) else {
                mixed = true;
                continue;
            };
            let group = groups.entry(claim).or_default();
            let indices = &mut group.indices[role];
            if role == OriginalTemplateRole::Original as usize && indices.is_empty() {
                order.push(claim);
            }
            group.ambiguous |= !indices.is_empty();
            indices.push(index);
            if let Some(id) = registration {
                if group.registration.replace(id).is_some_and(|previous| previous != id) {
                    group.ambiguous = true;
                }
            }
        }
    }
    let mut complete = Vec::new();
    let mut contested = Vec::new();
    for key in order {
        let group = &groups[&key];
        if group.indices.iter().any(|role| role.is_empty() || role.len() > MAX_ROWS_PER_ROLE) {
            continue;
        }
        if group.ambiguous {
            // Unauthenticated duplicate hints cannot disqualify a winner.
            // Let native review see every alternative together on its own turn.
            contested.push(group);
        } else {
            complete.push(group);
        }
    }
    let pages = complete.len().div_ceil(MAX_ROWS_PER_ROLE);
    let total = pages + contested.len() + usize::from(mixed);
    if total == 0 {
        return ordinary();
    }
    let page = (turn % total as u64) as usize;
    let selected = if page < pages {
        &complete[page * MAX_ROWS_PER_ROLE..complete.len().min((page + 1) * MAX_ROWS_PER_ROLE)]
    } else if let Some(group) = contested.get(page - pages) {
        std::slice::from_ref(group)
    } else {
        return ordinary();
    };
    let mut result = Vec::with_capacity(MAX_ROWS_PER_ROLE * 4);
    for (role, members) in rows.iter().enumerate() {
        for group in selected {
            result.extend(group.indices[role].iter().map(|&index| members[index].clone()));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_gc2::{original::OriginalAnnex, runtime::OriginalBinding},
        palw_state_v2::PalwBondKeyV2,
        palw_tb1::{
            fast_court_consent::{DutyRoleV1, DutyTermsV1, native_terms},
            material_supplier::FUNDED_PAYLOAD_BYTES,
        },
    };
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;

    fn packet(n: u64, registration: u64) -> [Arc<Transaction>; 4] {
        let id = Hash64::from_u64_word;
        let claim = id(n);
        let original = Qf1OriginalCarrier {
            body: &[0; 320],
            signature: &[0; 4627],
            gc2: Some(OriginalAnnex {
                binding: OriginalBinding {
                    version: 1,
                    execution_context: id(1),
                    attempt: id(2),
                    work_key: id(3),
                    original: claim,
                    body: id(4),
                },
                signature: &[0; 4627],
                job_tokens: None,
            }),
        }
        .encode();
        let reference = Moe2AwardReference { claim, attempt: [1; 32], close: id(2), slot: n, reservation: id(3) }.encode().to_vec();
        let duty = |role, tag: &[u8], size| {
            let mut legacy = tag.to_vec();
            legacy.resize(size, 1);
            DutyTermsV1 {
                version: 1,
                network: id(1),
                profile: id(2),
                cycle_terms: id(3),
                registration: id(registration),
                claim,
                role,
                actor: id(6),
                bond: PalwBondKeyV2(TransactionOutpoint::new(id(7), 0)),
                lot: 1,
                principal: 2,
                native_terms: native_terms(&legacy),
                public_window_ms: 21_600_000,
                preserve_unresolved: true,
            }
            .wrap(&legacy, &[&MLDSA87Signature::new([0; 4627])])
            .unwrap()
        };
        [
            original,
            reference,
            duty(DutyRoleV1::Miner, PRODUCER_TAG, 8 + 68 + 4627),
            duty(DutyRoleV1::Supplier, FUNDED_TAG, FUNDED_PAYLOAD_BYTES),
        ]
        .map(|payload| Arc::new(Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)))
    }

    fn window(count: usize) -> [Vec<Arc<Transaction>>; 4] {
        let mut rows: [Vec<_>; 4] = std::array::from_fn(|_| Vec::new());
        for n in 1..=count as u64 {
            for (members, tx) in rows.iter_mut().zip(packet(n, n + 1)) {
                members.push(tx);
            }
        }
        rows[1].reverse();
        rows[2].rotate_left(count / 2);
        rows[3].rotate_left(count / 4);
        rows
    }

    #[test]
    fn dag_original_independent_arrival_orders_share_one_bounded_page() {
        for count in [2usize, 4, 8, 9, 16, 32] {
            let rows = window(count);
            let mut seen = HashSet::new();
            for turn in 0..count.div_ceil(MAX_ROWS_PER_ROLE) {
                let page = shortlist_originals(rows.clone(), turn as u64);
                assert!(!page.is_empty() && page.len() <= MAX_ROWS_PER_ROLE * 4);
                let mut sets =
                    page.chunks_exact(page.len() / 4).map(|part| part.iter().map(|tx| hint(tx).unwrap().0).collect::<HashSet<_>>());
                let originals = sets.next().unwrap();
                assert!(sets.all(|other| other == originals));
                for claim in originals {
                    assert!(seen.insert(claim));
                }
            }
            assert_eq!(seen.len(), count);
        }
    }

    #[test]
    fn dag_original_legacy_rows_keep_an_ordinary_turn() {
        let mut rows = window(9);
        let legacy = Qf1OriginalCarrier { body: &[0; 320], signature: &[0; 4627], gc2: None }.encode();
        rows[0].insert(0, Arc::new(Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, legacy)));
        let page = shortlist_originals(rows.clone(), 0);
        assert!(page.iter().all(|tx| hint(tx).is_some()));
        let ordinary = shortlist_originals(rows.clone(), 2);
        assert!(Arc::ptr_eq(&ordinary[0], &rows[0][0]));
        assert_eq!(ordinary.len(), 4 * MAX_ROWS_PER_ROLE);
    }

    #[test]
    fn dag_original_conflicting_registration_duplicate_and_missing_rows_do_not_displace_other_claims() {
        let mut rows = window(10);
        let claim = |n| Hash64::from_u64_word(n);
        let wrong = packet(1, 99);
        let supplier = rows[3].iter_mut().find(|tx| hint(tx).unwrap().0 == claim(1)).unwrap();
        *supplier = wrong[3].clone();
        rows[1].retain(|tx| hint(tx).unwrap().0 != claim(2));
        rows[2].push(packet(3, 4)[2].clone());
        let page = shortlist_originals(rows.clone(), 0);
        assert_eq!(page.len(), 7 * 4);
        assert!(page.iter().all(|tx| ![claim(1), claim(2), claim(3)].contains(&hint(tx).unwrap().0)));
        for (turn, id, expected) in [(1, 1, 4), (2, 3, 5)] {
            let competing = shortlist_originals(rows.clone(), turn);
            assert_eq!(competing.len(), expected);
            assert!(competing.iter().all(|tx| hint(tx).unwrap().0 == claim(id)));
        }
        assert!(shortlist_originals(window(33), 0).is_empty());
    }
}
