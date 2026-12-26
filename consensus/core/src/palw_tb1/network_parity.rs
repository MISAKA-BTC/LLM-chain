//! RFC-0020. Exercise the same engine with all three daemon network selectors.
//! These probes compare economic effects, never authorize a profile or export
//! a signature. Only the branch-local round trip compares commitments.
use super::{
    common_role::handover::generation::{
        edge_contract::book::{Book, Error, Slot},
        selected_edges::{Clock, Header, Lane, Status},
    },
    rebootstrap::RecoveryPurpose,
    stage_capacity::TESTNET12_INITIAL_POLICY,
};
use crate::{
    Hash64,
    config::params::Params,
    network::{NetworkId, NetworkType},
    palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwBudgetWriteV1, palw_model_bond_allocation_estimate_v1},
    palw_state_v2::PalwBondKeyV2,
    tx::TransactionOutpoint,
};

fn profiles() -> [Params; 3] {
    let [dev, test, main] =
        [NetworkId::new(NetworkType::Devnet), NetworkId::with_suffix(NetworkType::Testnet, 12), NetworkId::new(NetworkType::Mainnet)]
            .map(Params::from);
    let test = test.override_params(serde_json::from_slice(include_bytes!("common_rebootstrap/g1/rc3.json")).unwrap()).unwrap();
    assert!(test.is_palw_testnet12_genesis());
    let ids = [dev.genesis.hash, test.genesis.hash, main.genesis.hash];
    assert_eq!(ids.into_iter().collect::<std::collections::BTreeSet<_>>().len(), 3);
    [dev, test, main]
}

#[test]
fn identical_native_carrier_costs_conflicts_and_book_restore() {
    let [dev, test, main] = profiles().map(|params| {
        let policy = TESTNET12_INITIAL_POLICY;
        let rows = RecoveryPurpose::ORDERED.map(|purpose| {
            assert!(policy.successor_demand(&params, purpose, [0, 1, 1, 1]).is_none());
            policy.successor_demand(&params, purpose, [1; 4]).unwrap()
        });
        let [compute, transient, work, io, transport, stock] = policy.partition.0;
        let cap = [1, transport, compute, transient, compute.max(transient), work, io, transport, stock];
        let coin = (params.genesis.hash.as_bytes(), 0);
        let mut book = Book::new(cap).unwrap();
        let mut slots = Vec::new();
        for (i, service) in rows.iter().enumerate() {
            for (j, load) in service.iter().enumerate() {
                let start = 1 + (5 * i + j) as u64;
                slots.push(Slot { start, end: start + 1, load: *load });
            }
        }
        book.reserve([1; 64], &slots, &[coin]).unwrap();
        let committed = book.encode();
        let mut restored = Book::decode(&committed).unwrap();
        assert_eq!(restored, book);
        assert_eq!(restored.reserve([2; 64], &slots, &[coin]), Err(Error::CoinInUse));
        assert_eq!(restored.reserve([2; 64], &slots[4..5], &[]), Err(Error::Capacity { edge: 5, axis: 0 }));
        assert_eq!(restored.encode(), committed);
        restored.release([1; 64]).unwrap();
        assert_eq!(restored.reserve([1; 64], &slots, &[coin]), Err(Error::OwnerUsed));
        restored.reserve([2; 64], &slots, &[coin]).unwrap();
        rows
    });
    assert_eq!(dev, test);
    assert_eq!(test, main);
}

#[test]
fn selected_edges_ignore_blue_gaps_but_not_deadlines_or_occupancy() {
    let results = profiles().map(|params| {
        let origin = Header { block: params.genesis.hash.as_bytes(), parent: [255; 64], blue: 1000, daa: 100 };
        let lane = Lane {
            start_edges: 1,
            phase_edges: [48, 16, 16, 16],
            min_blue: [1001, 1049, 1065, 1081, 1097, 1098],
            freeze_from_daa: 149,
            release_daa: 150,
            end_daa: 151,
            max_edges: 98,
        };
        let mut clock = Clock::new(origin.block, origin, lane, [1; 4]).unwrap();
        let mut parent = origin;
        for edge in 1..=97u8 {
            let h = Header {
                parent: parent.block,
                block: [edge; 64],
                blue: parent.blue + if edge == 49 { 3 } else { 1 },
                daa: 100 + u64::from(edge) / 2,
            };
            assert_eq!(clock.advance(h, false).unwrap(), Status::Pending);
            parent = h;
        }
        let mut out = vec![];
        for (block, daa, occupied) in [(98, 149, true), (99, 150, false), (100, 149, false)] {
            let h = Header { parent: parent.block, block: [block; 64], blue: parent.blue + 2, daa };
            out.push(clock.advance(h, occupied).unwrap());
            clock.rewind(parent).unwrap();
            assert_eq!(clock.edges(), 97);
        }
        out
    });
    for out in results {
        assert_eq!(out, [Status::OccupiedFreeze, Status::Expired, Status::TimingOnly]);
    }
}

#[test]
fn model_escrow_uses_local_outpoints_with_equal_deltas_and_reversible_roots() {
    let results = profiles().map(|params| {
        let model = params.genesis.hash;
        let bond = PalwBondKeyV2(TransactionOutpoint::new(model, 1));
        let allocation = palw_model_bond_allocation_estimate_v1();
        let before = PalwBondBudgetStateV1::new(1, &PalwBondBudgetPolicyV1::opv_mechanics_probe_v1());
        let mut s = before.clone();
        let mut j = Vec::new();
        let capital = 100_000_000;
        s.assign(&allocation, bond, &[(model, capital)], 1, capital, 0, |id| *id == model, &mut j).unwrap();
        let index = allocation.assignment_promotion_epoch(0);
        s.roll_epoch(&allocation, index, index * allocation.epoch_daa, |key| (capital, *key == bond), &mut j);
        s.accrue(500_000_000_000, &mut j);
        let first = s.reserve_model_reward(&model, 444_562_014_000, &mut j);
        let second = s.reserve_model_reward(&model, u64::MAX, &mut j);
        let empty = s.reserve_model_reward(&model, 1, &mut j);
        let root = s.root_parts();
        for reverse in [true, false] {
            for i in 0..j.len() {
                match &j[if reverse { j.len() - 1 - i } else { i }] {
                    PalwBudgetWriteV1::Row { table, key, old, new } => s.apply_row(*table, key, old, new, reverse).unwrap(),
                    PalwBudgetWriteV1::Header { old, new } => {
                        s.header = if reverse { old.clone().unwrap() } else { new.clone().unwrap() }
                    }
                }
            }
            if reverse {
                assert_eq!(s, before);
            }
        }
        assert_eq!(s.root_parts(), root);
        (first, second, empty, s.model_available(&model))
    });
    assert_eq!(results, [(444_562_014_000, 55_437_986_000, 0, 0); 3]);
}

// Real selected-parent deltas from the pinned RC3 capture (734 headers),
// SHA256 4f561f1f4c190b7814730f8ceac937af219a1aff14a404e3c0d8fc4a0f48a751.
// ASCII digits encode 2 * Blue delta + DAA delta. IDs below are local to
// the test, not historical signatures, selected roots or an admission.
#[test]
fn observed_rc3_progress_exercises_the_native_clock_in_each_profile() {
    let deltas = concat!(
        "32323232325432323232323232323232323232323232323232323232323232323232323232323232",
        "32323232323232323232323632343232323232323232323232323232323232323232323232323232",
        "32323232323232323232323232323232323232323232323432323232323232323232323232323232",
        "32323232323232323232325432323232323232323232323232323232323232323232323232323232",
        "32323232323232323232323232323232523432323232323232323232323232323232323232323232",
        "32323232323232323232323232323232323232323232323232323232323232323232323232323232",
        "32323232323232323232323232323232343432343232323232323232323232323232323232323232",
        "32323232323232323232323232323232323232323232323232323232323232323232323232323232",
        "32323232323232323232323234323232323232323232323232323232323432323232323232323232",
        "3232343232323",
    );
    assert_eq!(deltas.len(), 733);
    let outcomes = profiles().map(|p| {
        let mut parent = Header { block: p.genesis.hash.as_bytes(), parent: [255; 64], blue: 138032, daa: 35579 };
        let lane = Lane {
            start_edges: 1,
            phase_edges: [48, 16, 16, 16],
            min_blue: [138033, 138081, 138097, 138113, 138129, 138130],
            freeze_from_daa: 35946,
            release_daa: 35947,
            end_daa: 35948,
            max_edges: 733,
        };
        let mut clock = Clock::new(parent.block, parent, lane, [1; 4]).unwrap();
        let (mut gaps, mut stationary) = (0, 0);
        for (i, c) in deltas.bytes().enumerate() {
            let v = u64::from(c - b'0');
            assert!((2..=7).contains(&v));
            gaps += usize::from(v / 2 > 1);
            stationary += usize::from(v % 2 == 0);
            let mut block = p.genesis.hash.as_bytes();
            block[..8].copy_from_slice(&((i + 1) as u64).to_le_bytes());
            let child = Header { block, parent: parent.block, blue: parent.blue + v / 2, daa: parent.daa + v % 2 };
            let status = clock.advance(child, false).unwrap();
            if i + 1 < deltas.len() {
                assert_eq!(status, Status::Pending);
            }
            parent = child;
        }
        (gaps, stationary, parent.blue, parent.daa, clock.edges(), clock.status())
    });
    assert_eq!(outcomes, [(15, 366, 138781, 35946, 733, Status::TimingOnly); 3]);
}
