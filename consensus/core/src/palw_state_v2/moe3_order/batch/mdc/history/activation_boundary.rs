//! Contract selection only. The local pin table cannot install a public
//! manifest or bypass the production selected-parent checks.
use super::*;
use crate::config::params::{ForkActivation, TESTNET_PARAMS};
use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
use crate::palw_model_market_v1::moe3::mdc24::TICK;
use misaka_palw_kernel::rows::LedgerScalarsV1;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

fn profile() -> Profile {
    Profile {
        activation_daa: 10,
        max_step_ms: TICK,
        lot_atoms: 1,
        max_tick: 150,
        max_orders: 8,
        max_lots: 50,
        listing: None,
        mdc: Some(Trial::MAINNET_V4),
    }
}

fn pin(network: Hash64, parent: Hash64) -> Approved {
    let manifest = Manifest {
        network,
        parent,
        parent_root: h(80),
        profile: profile(),
        opening: Opening {
            cut_ms: WINDOW + 1,
            covered_from_ms: 1,
            issued_before_window: 0,
            issued_total: 0,
            reserved_window: 0,
            outstanding: 0,
            sources: 0,
        },
        rows: &[],
        retired: &[],
    };
    Approved { digest: manifest.digest().unwrap(), manifest, book: OnceLock::new() }
}

#[test]
fn mdc_boundary_reselects_the_approved_network_parent_and_root_after_undo() {
    let mut broken = pin(h(3), h(30));
    broken.digest = h(99);
    let pins = [pin(h(1), h(11)), pin(h(2), h(21)), broken];
    assert!(lookup(&pins, h(4)).unwrap().is_none());
    assert!(lookup(&pins, h(3)).is_err());
    for (network, parent, index) in [(1, 11, 0), (2, 21, 1), (1, 11, 0)] {
        let book = lookup(&pins, h(network)).unwrap().unwrap();
        assert_eq!(book.opening_id(h(network), h(parent), h(80), 10).unwrap(), pins[index].digest);
        for (block, root, cut) in [(parent + 1, 80, 10), (parent, 81, 10), (parent, 80, 9), (parent, 80, 11)] {
            assert!(book.opening_id(h(network), h(block), h(root), cut).is_err());
        }
    }
    assert!(lookup(&[pin(h(1), h(11)), pin(h(1), h(12))], h(1)).is_err());
}

fn state(network: u64, daa: u64, block: u64, clock: Option<Clock>) -> PalwChainStateV2 {
    let mut state = PalwChainStateV2::genesis();
    let mut route =
        PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(network), h(90)), None, LedgerScalarsV1 { daa, burned: 0 });
    if let Some(value) = clock {
        route.aux.insert((TABLE, CLOCK.to_vec()), borsh::to_vec(&value).unwrap());
    }
    state.kernel_route = Some(route);
    state.last_point = Some(PalwBlockContextV2 { block: h(block), daa_score: daa, blue_score: block, subsidy: 0 });
    state
}

#[test]
fn mdc_issuance_separates_no_contract_from_missing_or_foreign_history() {
    let p = profile();
    let before = state(1, 9, 40, None);
    let at = state(1, 10, 41, Some((55, 55, p)));
    let next = state(1, 11, 42, Some((55, 56, p)));
    assert_eq!(before.mdc24_new_issuance(&state(1, 8, 39, None), None, h(88)).unwrap(), None);
    assert_eq!(at.mdc24_new_issuance(&before, Some(p), h(88)).unwrap(), Some(0));
    assert_eq!(next.mdc24_new_issuance(&at, Some(p), h(88)).unwrap(), Some(0));
    assert!(next.mdc24_new_issuance(&at, None, h(88)).is_err());
    assert!(state(1, 11, 42, None).mdc24_new_issuance(&at, None, h(88)).is_err());
    for fork in [
        state(2, 10, 43, Some((55, 55, p))),
        state(1, 10, 43, Some((54, 55, p))),
        state(1, 10, 43, Some((55, 57, p))),
        state(1, 10, 43, Some((55, 55, Profile { max_orders: 7, ..p }))),
        state(1, 10, 43, None),
    ] {
        assert!(next.mdc24_new_issuance(&fork, Some(p), h(88)).is_err());
    }
    // A missing profile must not downgrade an unapproved predecessor debt
    // to an empty fresh network, including at a checkpoint without CLOCK.
    let mut orphan = state(1, 9, 44, None);
    let key = (TABLE, CUT.to_vec());
    orphan.kernel_route.as_mut().unwrap().aux.insert(key.clone(), borsh::to_vec(&(h(3), h(4), h(5))).unwrap());
    assert!(orphan.mdc24_new_issuance(&before, None, h(88)).is_err());
    orphan.kernel_route.as_mut().unwrap().aux.remove(&key);
    assert_eq!(orphan.mdc24_new_issuance(&before, None, h(88)).unwrap(), None);
}

#[test]
fn moe3_reselects_the_original_source_and_acceptance_fee_fences() {
    let mut p = TESTNET_PARAMS;
    p.palw_current_protocol_v1 = Some(ForkActivation::new(8));
    p.palw_moe3_burn_only = Some(ForkActivation::new(10));
    p.palw_moe3_market_burn_v2 = Some(ForkActivation::new(12));
    p.palw_batch_auction = Some(profile());
    p.check_moe3_market_fences().unwrap();
    for (daa, fees, burn) in [
        (9, false, false),
        (10, true, false),
        (11, true, false),
        (12, true, true),
        (13, true, true),
        (9, false, false),
        (12, true, true),
    ] {
        assert_eq!(p.moe3_burn_only_at(daa), fees);
        assert_eq!(p.moe3_market_burn_active(daa), burn);
    }
    // A newly active book cannot reprice a legacy source.
    assert!(p.moe3_market_burn_active(13));
    assert!(!p.moe3_market_burn_active(11));
    p.palw_moe3_burn_only = Some(ForkActivation::new(11));
    assert!(p.check_moe3_market_fences().is_err());
    p.palw_moe3_burn_only = Some(ForkActivation::never());
    p.palw_moe3_market_burn_v2 = None;
    assert!(!p.moe3_burn_only_at(u64::MAX));
    assert!(!p.moe3_market_burn_active(u64::MAX));
}

#[test]
fn mdc_saved_clock_reopens_only_once_after_listing_fork_switch() {
    let old = profile();
    let listed = Profile { listing: Some(venue::Policy { low: 95, reference: 100, high: 105, max_matches: 4 }), ..old };
    let before = state(1, 9, 40, None);
    let mut child = state(1, 10, 41, None);
    let initial = child.state_root();
    let change = |profile: Profile| {
        let value: Clock = (55, 55, profile);
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: CLOCK.to_vec(), old: None, new: Some(borsh::to_vec(&value).unwrap()) }
    };
    let saved = borsh::to_vec(&change(old)).unwrap();
    let delta: PalwDeltaEntryV2 = borsh::from_slice(&saved).unwrap();
    apply_delta_entry(&mut child, &delta, false).unwrap();
    let old_root = child.state_root();
    assert!(apply_delta_entry(&mut child, &delta, false).is_err());
    apply_delta_entry(&mut child, &delta, true).unwrap();
    assert_eq!(child.state_root(), initial);

    let mut sibling = state(1, 10, 42, None);
    let listing = change(listed);
    apply_delta_entry(&mut sibling, &listing, false).unwrap();
    assert!(sibling.mdc24_new_issuance(&before, Some(old), h(88)).is_err());
    assert_eq!(sibling.mdc24_new_issuance(&before, Some(listed), h(88)).unwrap(), Some(0));
    assert!(apply_delta_entry(&mut sibling, &delta, true).is_err());

    apply_delta_entry(&mut child, &delta, false).unwrap();
    assert_eq!(child.state_root(), old_root);
    assert_eq!(child.mdc24_new_issuance(&before, Some(old), h(88)).unwrap(), Some(0));
}
