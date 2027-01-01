//! Replay of the existing first-launch contract. Inputs belong to one
//! authenticated parent, acceptance journal and child. No registry is stored
//! separately, and replay never publishes the temporary state.
use super::*;
use crate::palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwStateDeltaV2};
use std::collections::BTreeSet;

/// Select additional validation only. Installation, the approved Mainnet
/// card and the T12 migration fence remain the responsibility of Params.
pub fn fresh_falcon_profile(params: &crate::config::params::Params) -> Option<LaunchRules> {
    // Exclude the old genesis even if relabelled. The selected reader checks
    // the paid manifest or the approved Genesis card, pins and genesis binding.
    if params.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash || params.t12_pq_rules.is_some() {
        return None;
    }
    wallet::reader_launch(params)
}

/// A history reader is not a launch permission. Select the same pinned
/// account contract as the original writer, including native-only trials.
/// In particular, an arbitrary launch without a Falcon schedule is not a
/// native trial. T12 continues to use its adoption receipt.
#[derive(Clone, Copy, Debug)]
pub struct FreshPqHistory {
    profile: LaunchRules,
    network: Hash64,
}

impl FreshPqHistory {
    pub fn from_params(params: &crate::config::params::Params) -> Option<Self> {
        let profile = if params.native_pq_v1.is_some() {
            wallet::Reader::Native.launch(params)?
        } else {
            fresh_falcon_profile(params)?
        };
        let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        Some(Self { profile, network })
    }

    pub fn activation_daa(&self) -> u64 {
        self.profile.activation_daa
    }

    pub fn check<'a>(
        &self,
        parent: &PalwChainStateV2,
        delta: &PalwStateDeltaV2,
        carriers: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<()> {
        check_history(parent, delta, &self.profile, Some(self.network), carriers)
    }
}

/// Common restore checks for a fresh registry. The caller has already
/// verified the selected checkpoint, network identity and installed rules.
pub fn check_fresh_falcon_restore(
    params: &crate::config::params::Params,
    block: Hash64,
    state: &PalwChainStateV2,
) -> std::result::Result<(), &'static str> {
    if params.is_palw_testnet12_genesis() {
        return Ok(());
    }
    // Check the installed release on restart too. Neither an old
    // checkpoint nor a suspended operator pin can select a new table.
    auth_limits::scheduled(params)?;
    let profile = fresh_falcon_profile(params);
    if params.t12_pq_rules.is_some() || (profile.is_none() && params.evm_pq_launch.is_some_and(|p| p.falcon.is_some())) {
        return Err("unapproved or mixed Falcon launch");
    }
    check_resolved_registry(params, block, state, profile)
}

fn check_resolved_registry(
    params: &crate::config::params::Params,
    block: Hash64,
    state: &PalwChainStateV2,
    profile: Option<LaunchRules>,
) -> std::result::Result<(), &'static str> {
    let route = state.kernel_route_state_v1();
    let Some(profile) = profile else {
        return if route.is_some_and(|r| r.has_falcon_rows()) {
            Err("Falcon rows without the original launch profile")
        } else {
            Ok(())
        };
    };
    profile.validate_pins()?;
    if !profile.falcon.is_some_and(|s| s.genesis == params.genesis.hash) {
        return Err("Falcon profile differs from the selected genesis");
    }
    let point = state.last_point().filter(|p| p.block == block).ok_or("wrong selected Falcon checkpoint")?;
    let Some(route) = route else {
        return if point.daa_score < profile.activation_daa { Ok(()) } else { Err("missing activated Falcon registry") };
    };
    let domain = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if route.header.policy.network_domain != domain.as_bytes() {
        return Err("Falcon registry belongs to another network");
    }
    route.check_fresh_registry(&profile, point.daa_score).map_err(|_| "invalid selected Falcon registry")
}

fn authority_rows(delta: &PalwStateDeltaV2) -> impl Iterator<Item = &PalwDeltaEntryV2> {
    delta.entries.iter().filter(|entry| {
        matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, .. } if key.starts_with(b"PQ/"))
    })
}

/// Includes unknown versions so a first-launch reader cannot skip them.
/// The caller must independently check carrier coverage even on an empty edge.
pub fn has_authority_delta(delta: &PalwStateDeltaV2) -> bool {
    authority_rows(delta).next().is_some()
}

fn selected_edge(parent: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<()> {
    let mut points = delta.entries.iter().filter_map(|entry| match entry {
        PalwDeltaEntryV2::LastPoint { old, new } => Some((old.as_ref(), new.as_ref())),
        _ => None,
    });
    if points.next() != Some((parent.last_point(), Some(&delta.point)))
        || points.next().is_some()
        || parent.last_point().is_some_and(|p| {
            p.block == delta.point.block || p.blue_score >= delta.point.blue_score || p.daa_score > delta.point.daa_score
        })
    {
        return Err(invalid("PQ journal differs from selected parent or child"));
    }
    Ok(())
}

/// Profile-independent invariants checked on the original forward edge.
/// Full undo reaches this check only after reconstructing the exact parent.
/// Historical dual-key recovery remains possible under its original rules.
pub(super) fn check_edge(parent: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<()> {
    selected_edge(parent, delta)?;
    let active = parent.kernel_route_state_v1().map(|r| r.pq_normal_active(delta.point.daa_score)).transpose()?.unwrap_or(true);
    for entry in authority_rows(delta) {
        let PalwDeltaEntryV2::KernelRouteRow { key, old, new, .. } = entry else { return Err(invalid("unexpected PQ journal kind")) };
        if key == FREEZE {
            let raw = new.as_deref().ok_or_else(|| invalid("missing emergency freeze decision"))?;
            let decision: FreezeRecord = borsh::from_slice(raw)?;
            if old.is_some()
                || parent.last_point().map(|p| p.block) != Some(decision.signed_parent)
                || decision.boundary <= delta.point.daa_score
            {
                return Err(invalid("emergency freeze signed for a different parent or boundary"));
            }
        } else if !active && (key.starts_with(falcon::PREFIX) || (key.starts_with(PREFIX) && old.is_none())) {
            return Err(invalid("PQ enrolment or Falcon registration after freeze"));
        }
    }
    Ok(())
}

/// The acceptance fold reads only the freeze and the two rows for the
/// command's address. Materialize these lazily. Once a row has been updated,
/// later commands see that update, including a stale registration after an
/// account rotation. All three journal types are insertions or replacements.
fn load_owner(
    staged: &mut PalwKernelRouteStateV1,
    source: &PalwKernelRouteStateV1,
    network: Hash64,
    profile: &LaunchRules,
    parent_daa: u64,
    raw: &[u8],
) -> Result<()> {
    let owner = if let Some(payload) = raw.strip_prefix(misaka_pq_auth::account::COMMAND_MAGIC) {
        payload.get(1..65).map(Hash64::from_slice)
    } else {
        misaka_pq_auth::evm::falcon512::Registration::header(raw).map(|(id, _)| id)
    };
    let Some(owner) = owner else { return Ok(()) };
    let address = internal_address(network, owner);
    let slot = (TABLE, key(address));
    if staged.aux.contains_key(&slot) {
        return Ok(());
    }
    let account = source.aux.get(&slot).map(|v| decode(network, &slot.1, v)).transpose()?;
    if account.is_some() && parent_daa < profile.activation_daa {
        return Err(invalid("premature parent PQ account"));
    }
    if let Some(((_, _, generation, suite), _)) = source.checked_falcon_row(address, account)?
        && !profile.falcon.is_some_and(|schedule| {
            schedule.register_from <= parent_daa && (generation, suite) == (schedule.generation, schedule.suite)
        })
    {
        return Err(invalid("parent Falcon binding differs from original schedule"));
    }
    for slot in [slot, (TABLE, falcon::key(address))] {
        if let Some(value) = source.aux.get(&slot) {
            staged.aux.insert(slot, value.clone());
        }
    }
    Ok(())
}

/// Verify one authenticated edge in native acceptance order. The caller
/// supplies the original chain profile and all accepted lifecycle PQ bodies,
/// including paid commands that had no effect. It must pin the parent, source
/// transactions and child commitment independently of this read.
///
/// Historical EVM/UTXO vacancy was not persisted as a separate witness.
/// Only an authenticated initial insertion can attest to it here. An omitted
/// enrolment can never be inferred from a signed body or today's empty slot.
pub fn check_falcon_history<'a>(
    parent: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    profile: &LaunchRules,
    carriers: impl IntoIterator<Item = &'a [u8]>,
) -> Result<()> {
    if profile.falcon.is_none() {
        return Err(invalid("missing Falcon history profile"));
    }
    check_history(parent, delta, profile, None, carriers)
}

fn check_history<'a>(
    parent: &PalwChainStateV2,
    delta: &PalwStateDeltaV2,
    profile: &LaunchRules,
    network: Option<Hash64>,
    carriers: impl IntoIterator<Item = &'a [u8]>,
) -> Result<()> {
    let mut bodies = carriers.into_iter().peekable();
    if !has_authority_delta(delta) && bodies.peek().is_none() {
        return Ok(());
    }
    let previous = parent.last_point().ok_or_else(|| invalid("missing selected PQ parent"))?;
    selected_edge(parent, delta)?;
    if delta.point.daa_score < profile.activation_daa {
        return Err(invalid("unexpected PQ history before activation"));
    }
    // Activation can coincide with the first route writer. Absence alone
    // is never evidence of an empty registry. Only the authenticated
    // None -> header insertion on that crossing establishes one.
    let opening;
    let source = if let Some(source) = parent.kernel_route_state_v1() {
        source
    } else {
        let missing = || Error::new(ErrorKind::WouldBlock, "historical parent PQ registry unavailable");
        if previous.daa_score >= profile.activation_daa {
            return Err(missing());
        }
        let first = delta.entries.iter().find(|entry| matches!(entry, PalwDeltaEntryV2::KernelRouteHeader { .. }));
        match first {
            Some(PalwDeltaEntryV2::KernelRouteHeader { old: None, new: Some(header) }) => {
                opening = PalwKernelRouteStateV1::with_header(header.clone());
                &opening
            }
            _ => return Err(missing()),
        }
    };
    if network.is_some_and(|expected| source.header.policy.network_domain != expected.as_bytes()) {
        return Err(invalid("PQ history belongs to a different genesis"));
    }
    if source.pq_t12_receipt()?.is_some() {
        return Err(invalid("unexpected prior adoption at first launch"));
    }
    let mut admitted = BTreeSet::new();
    for entry in authority_rows(delta) {
        if let PalwDeltaEntryV2::KernelRouteRow { key, old: None, .. } = entry
            && let Some(suffix) = key.strip_prefix(PREFIX)
        {
            let address: [u8; 20] = suffix.try_into().map_err(|_| invalid("invalid enrolled account address"))?;
            if !admitted.insert(address) {
                return Err(invalid("repeated first enrollment"));
            }
        }
    }
    parent.exclude_pq_position_owners(&mut admitted, None);
    replay(source, previous, delta, profile, bodies, &admitted)
}

fn replay<'a>(
    source: &PalwKernelRouteStateV1,
    previous: &PalwBlockContextV2,
    delta: &PalwStateDeltaV2,
    profile: &LaunchRules,
    carriers: impl IntoIterator<Item = &'a [u8]>,
    admitted: &BTreeSet<[u8; 20]>,
) -> Result<()> {
    let network = Hash64::from_bytes(source.header.policy.network_domain);
    let mut staged = PalwKernelRouteStateV1::with_header(source.header.clone());
    let freeze = (TABLE, FREEZE.to_vec());
    if let Some(raw) = source.aux.get(&freeze) {
        staged.aux.insert(freeze, raw.clone());
    }
    let check_registry = |registry: &PalwKernelRouteStateV1, daa| {
        if profile.falcon.is_some() {
            registry.check_fresh_registry(profile, daa)
        } else {
            registry.check_fresh_native_registry(profile, daa)
        }
    };
    check_registry(&staged, previous.daa_score)?;
    let mut rows = authority_rows(delta);
    for body in carriers {
        // Match TransactionValidator::check_owner_recovery_profile. The
        // legacy native contract retains its own signed freeze recovery.
        if !is_authority_carrier(body) || (profile.falcon.is_some() && legacy_direct_recovery(body)) {
            return Err(invalid("unexpected carrier under first PQ launch"));
        }
        load_owner(&mut staged, source, network, profile, previous.daa_score, body)?;
        let Ok(change) = staged
            .pq_authority_change(profile, previous.block, delta.point.daa_score, body, |address| Ok(admitted.contains(&address)))
        else {
            // Consensus accepts the fee even if an expired command, duplicate
            // enrollment or superseded approval cannot update the registry.
            continue;
        };
        if rows.next() != Some(&change) {
            return Err(invalid("PQ effect differs from accepted carrier order or original bytes"));
        }
        let PalwDeltaEntryV2::KernelRouteRow { table, key, old, new: Some(new) } = change else {
            return Err(invalid("invalid first-launch PQ effect"));
        };
        if staged.aux.insert((table, key), new) != old {
            return Err(invalid("discontinuous PQ journal"));
        }
    }
    if rows.next().is_some() {
        return Err(invalid("PQ effect has no accepted original"));
    }
    check_registry(&staged, delta.point.daa_score)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::palw_state_v2::{PalwStateCarriageV2, PalwStateParamsV2, apply_delta_v2, revert_delta_v2};

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn point(n: u64) -> PalwBlockContextV2 {
        PalwBlockContextV2 { block: h(n), daa_score: n, blue_score: n, subsidy: 0 }
    }
    fn rules() -> LaunchRules {
        LaunchRules {
            falcon: Some(FalconSchedule { genesis: h(1), generation: 5, suite: 9, register_from: 4, spend_from: 8 }),
            activation_daa: 1,
            slh_verify_gas: 100.try_into().unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 1,
        }
    }
    fn state_params() -> PalwStateParamsV2 {
        PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap()
    }
    fn state(registry: PalwKernelRouteStateV1) -> PalwChainStateV2 {
        let mut saved = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        saved.last_point = Some(point(7));
        saved.kernel_route = Some(registry);
        saved.into_state(&state_params(), None).unwrap()
    }
    fn registry() -> PalwKernelRouteStateV1 {
        PalwKernelRouteStateV1::new(crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default())
    }
    fn edge() -> PalwStateDeltaV2 {
        PalwStateDeltaV2 { point: point(8), entries: vec![PalwDeltaEntryV2::LastPoint { old: Some(point(7)), new: Some(point(8)) }] }
    }
    fn account(owner: Hash64) -> AccountPolicy {
        AccountPolicy { owner, generation: 0, key_commitment: h(14), require_both_for_spend: false }
    }
    fn binding(owner: Hash64, sequence: u64, digest: Hash64) -> Vec<u8> {
        let row: falcon::Row = ((owner, 0, 5, 9), (sequence, digest));
        borsh::to_vec(&row).unwrap()
    }

    #[test]
    fn first_launch_restore_follows_installed_rules_and_preserves_t12_boundary() {
        use crate::config::params::{DEVNET_PARAMS, MAINNET_PARAMS, TESTNET_PARAMS, palw_t12_shipped_params};
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        // Synthetic reader fixtures only. No override installs a public profile.
        let mut unapproved = TESTNET_PARAMS;
        unapproved.net = crate::network::NetworkId::with_suffix(crate::network::NetworkType::Testnet, 13);
        for mut params in [DEVNET_PARAMS, TESTNET_PARAMS, MAINNET_PARAMS, unapproved] {
            let mut profile = rules();
            profile.falcon.as_mut().unwrap().genesis = params.genesis.hash;
            params.evm_pq_launch = Some(profile);
            assert!(fresh_falcon_profile(&params).is_none());
            let domain =
                crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
            let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(domain, h(1)), None, Default::default());
            let id = h(11);
            let at = internal_address(domain, id);
            route.aux.insert((TABLE, key(at)), encode(account(id)).unwrap());
            route.aux.insert((TABLE, falcon::key(at)), binding(id, 0, h(30)));
            let restored = state(route);
            assert!(check_fresh_falcon_restore(&params, h(7), &restored).is_err());
            // Exercise the registry checks in isolation without installing a release.
            let check = |at, state: &PalwChainStateV2| check_resolved_registry(&params, at, state, Some(profile));
            check(h(7), &restored).unwrap();
            assert!(check(h(6), &restored).is_err());
            assert!(check(h(7), &state(registry())).is_err());
            let mut saved = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
            saved.last_point = Some(PalwBlockContextV2 { daa_score: 0, ..point(1) });
            check(h(1), &saved.into_state(&state_params(), None).unwrap()).unwrap();
            let mut saved = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
            saved.last_point = Some(point(1));
            assert!(check(h(1), &saved.into_state(&state_params(), None).unwrap()).is_err());
            params.evm_pq_launch = None;
            assert!(check_fresh_falcon_restore(&params, h(7), &restored).is_err());
        }
        let mut old = palw_t12_shipped_params();
        old.evm_pq_launch = Some(rules());
        old.t12_pq_rules = None;
        assert!(fresh_falcon_profile(&old).is_none());
        old.net = MAINNET_PARAMS.net;
        assert!(fresh_falcon_profile(&old).is_none());
        assert!(check_fresh_falcon_restore(&old, h(7), &state(registry())).is_err());
    }

    #[test]
    fn two_owners_and_multiple_writes_per_block_roundtrip_and_reject_mixed_images() {
        let mut r = registry();
        for id in [h(11), h(12)] {
            let at = internal_address(h(1), id);
            r.aux.insert((TABLE, key(at)), encode(account(id)).unwrap());
            r.aux.insert((TABLE, falcon::key(at)), binding(id, 0, h(30)));
        }
        let parent = state(r);
        let mut delta = edge();
        for (id, n) in [(h(11), 0), (h(12), 0), (h(11), 1)] {
            delta.entries.push(PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: falcon::key(internal_address(h(1), id)),
                old: Some(binding(id, n, h(30 + n))),
                new: Some(binding(id, n + 1, h(31 + n))),
            });
        }
        let params = state_params();
        let root = parent.state_root();
        let child = apply_delta_v2(&parent, &delta, &params).unwrap();
        let cold = PalwStateCarriageV2::from_state(&child).into_state(&params, None).unwrap();
        assert_eq!(child.state_root(), cold.state_root());
        let query = |s: &PalwChainStateV2, id: Hash64| {
            s.kernel_route_state_v1().unwrap().evm_binding(id, internal_address(h(1), id), rules().falcon).unwrap().unwrap().1.unwrap()
        };
        assert_eq!(query(&cold, h(11)).generation, 2);
        assert_eq!(query(&cold, h(12)).generation, 1);
        assert_eq!(revert_delta_v2(&cold, &delta, &params).unwrap().state_root(), root);
        assert!(check_falcon_history(&parent, &delta, &rules(), []).is_err());
        // A fork keeps the generation but binds a different digest.
        let mut fork = delta.clone();
        if let PalwDeltaEntryV2::KernelRouteRow { new, .. } = &mut fork.entries[3] {
            *new = Some(binding(h(11), 2, h(99)));
        }
        assert!(revert_delta_v2(&cold, &fork, &params).is_err());
        delta.entries.swap(1, 3);
        assert!(apply_delta_v2(&parent, &delta, &params).is_err());
        assert_eq!(parent.state_root(), root);
    }

    #[test]
    fn key_exchange_preserves_the_original_payee_and_unqueued_award_on_each_branch() {
        use crate::palw_state_v2::PalwPayoutV2;
        let owner = h(11);
        let address = internal_address(h(1), owner);
        let mut route = registry();
        route.aux.insert((TABLE, key(address)), encode(account(owner)).unwrap());
        route.aux.insert((TABLE, falcon::key(address)), binding(owner, 0, h(30)));
        let mut rows = PalwStateCarriageV2::from_state(&state(route));
        rows.pending_payouts.insert(h(90), PalwPayoutV2 { payload: owner, amount: 417 });
        rows.reporter_rewards.insert(h(91), PalwPayoutV2 { payload: owner, amount: 51 });
        let params = state_params();
        let parent = rows.into_state(&params, None).unwrap();
        let inspect = |s: &PalwChainStateV2, point: Hash64, generation| {
            let holdings = s.selected_holdings_v1(point, None).unwrap();
            assert_eq!(holdings.root(), s.state_root());
            assert_eq!((holdings.pending_payout_sompi, holdings.reporter_award_sompi), (417, 51));
            assert!(holdings.pending_payouts().any(|(id, row)| *id == h(90) && (row.payload, row.amount) == (owner, 417)));
            assert!(holdings.reporter_awards().any(|(id, row)| *id == h(91) && (row.payload, row.amount) == (owner, 51)));
            let active = s.kernel_route_state_v1().unwrap().evm_binding(owner, address, rules().falcon).unwrap().unwrap();
            assert_eq!(active.1.unwrap().generation, generation);
        };
        inspect(&parent, h(7), 0u64);
        let mut d = edge();
        d.entries.push(PalwDeltaEntryV2::KernelRouteRow {
            table: TABLE,
            key: falcon::key(address),
            old: Some(binding(owner, 0, h(30))),
            new: Some(binding(owner, 1, h(31))),
        });
        let selected = apply_delta_v2(&parent, &d, &params).unwrap();
        let cold = PalwStateCarriageV2::from_state(&selected).into_state(&params, Some(selected.state_root())).unwrap();
        inspect(&cold, h(8), 1);
        assert!(cold.selected_holdings_v1(h(7), None).is_err());
        let rebased = revert_delta_v2(&cold, &d, &params).unwrap();
        assert_eq!(rebased.state_root(), parent.state_root());
        inspect(&rebased, h(7), 0);
        let replayed = apply_delta_v2(&rebased, &d, &params).unwrap();
        assert_eq!(replayed.state_root(), cold.state_root());
        inspect(&replayed, h(8), 1);
    }

    #[test]
    fn freeze_parent_and_boundary_are_rechecked_on_forward_and_reverse_edges() {
        let parent = state(registry());
        let change = |signed_parent, boundary| {
            let mut d = edge();
            let record = FreezeRecord { roster_generation: 1, signed_parent, boundary, decision: h(40) };
            d.entries.push(PalwDeltaEntryV2::KernelRouteRow {
                table: TABLE,
                key: FREEZE.to_vec(),
                old: None,
                new: Some(borsh::to_vec(&record).unwrap()),
            });
            d
        };
        let params = state_params();
        let d = change(h(7), 9);
        let child = apply_delta_v2(&parent, &d, &params).unwrap();
        assert!(child.kernel_route_state_v1().unwrap().pq_normal_active(8).unwrap());
        assert!(!child.kernel_route_state_v1().unwrap().pq_normal_active(9).unwrap());
        assert!(revert_delta_v2(&child, &d, &params).is_ok());
        assert!(apply_delta_v2(&parent, &change(h(6), 9), &params).is_err());
        assert!(apply_delta_v2(&parent, &change(h(7), 8), &params).is_err());
        let mut wrong = d.clone();
        wrong.point.block = h(91);
        assert!(revert_delta_v2(&child, &wrong, &params).is_err());
        assert!(check_falcon_history(&parent, &d, &rules(), []).is_err());
    }

    #[test]
    fn only_authenticated_initial_header_at_activation_can_open_a_missing_route() {
        let mut saved = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        saved.last_point = Some(point(7));
        let parent = saved.into_state(&state_params(), None).unwrap();
        let mut d = edge();
        let mut launch = rules();
        launch.activation_daa = 8;
        launch.falcon.as_mut().unwrap().register_from = 8;
        launch.falcon.as_mut().unwrap().spend_from = 9;
        // A paid malformed command is a no-op. Verifying that fact still
        // requires the original namespace and an authenticated parent.
        let read = |delta: &PalwStateDeltaV2, p: &LaunchRules| check_falcon_history(&parent, delta, p, [FREEZE_MAGIC.as_slice()]);
        assert_eq!(read(&d, &launch).unwrap_err().kind(), ErrorKind::WouldBlock);
        d.entries.push(PalwDeltaEntryV2::KernelRouteHeader { old: None, new: Some(registry().header) });
        read(&d, &launch).unwrap();
        assert_eq!(read(&d, &rules()).unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn fresh_launch_rejects_unknown_or_malformed_rows_and_inactive_carriers() {
        let mut route = registry();
        let p = rules();
        route.aux.insert((TABLE, b"unrelated".to_vec()), vec![0]);
        route.check_fresh_registry(&p, 0).unwrap();
        let mut malformed = route.clone();
        malformed.aux.insert((TABLE, b"PQ/account/v9/bad".to_vec()), vec![0]);
        assert!(malformed.check_fresh_registry(&p, 8).is_err());
        let mut misplaced = route.clone();
        misplaced.aux.insert((TABLE, key(internal_address(h(1), h(12)))), encode(account(h(11))).unwrap());
        assert!(misplaced.check_fresh_registry(&p, 8).is_err());
        let parent = state(route);
        let delta = edge();
        assert!(!has_authority_delta(&delta));
        check_falcon_history(&parent, &delta, &p, []).unwrap();
        let rejected = [misaka_pq_auth::account::COMMAND_MAGIC.as_slice(), &[2]].concat();
        assert!(check_falcon_history(&parent, &delta, &p, [rejected.as_slice()]).is_err());
        let inactive = LaunchRules { activation_daa: 9, ..p };
        assert!(check_falcon_history(&parent, &delta, &inactive, [FREEZE_MAGIC.as_slice()]).is_err());
    }

    #[test]
    fn native_history_checks_opening_domain_and_original_recovery_contract() {
        let mut parent = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        parent.last_point = Some(point(7));
        let parent = parent.into_state(&state_params(), None).unwrap();
        let mut d = edge();
        let header = registry().header;
        let network = Hash64::from_bytes(header.policy.network_domain);
        let native = FreshPqHistory { network, profile: LaunchRules { falcon: None, activation_daa: 8, ..rules() } };
        let command = [misaka_pq_auth::account::COMMAND_MAGIC.as_slice(), &[2]].concat();
        let read = |reader: &FreshPqHistory, d: &PalwStateDeltaV2| reader.check(&parent, d, [command.as_slice()]);
        assert_eq!(read(&native, &d).unwrap_err().kind(), ErrorKind::WouldBlock);
        d.entries.push(PalwDeltaEntryV2::KernelRouteHeader { old: None, new: Some(header) });
        // A malformed native recovery carrier is fee-only. It cannot create
        // an account or be used under a different registration contract.
        read(&native, &d).unwrap();
        assert!(read(&FreshPqHistory { network: h(98), ..native }, &d).is_err());
        assert!(read(&FreshPqHistory { profile: LaunchRules { activation_daa: 9, ..native.profile }, ..native }, &d).is_err());
        assert!(check_falcon_history(&parent, &d, &native.profile, [command.as_slice()]).is_err());
    }

    // Called by the existing signed-carriage fixture. Reuses its exact bytes,
    // including the exchange that keeps the same transaction nonce.
    pub(in crate::pq_accounts) fn signed_sequence(
        route: &PalwKernelRouteStateV1,
        profile: &LaunchRules,
        enrollment: &[u8],
        first: &[u8],
        exchange: &[u8],
    ) {
        let empty = PalwKernelRouteStateV1::with_header(route.header.clone());
        let parent = state(empty.clone());
        let mut staging = empty;
        let mut delta = edge();
        for body in [enrollment, first, exchange] {
            let change = staging.pq_authority_change(profile, h(7), 8, body, |_| Ok(true)).unwrap();
            if let PalwDeltaEntryV2::KernelRouteRow { table, key, new: Some(value), .. } = &change {
                staging.aux.insert((*table, key.clone()), value.clone());
            }
            delta.entries.push(change);
        }
        let replay = |d: &PalwStateDeltaV2, rows: &[&[u8]]| check_falcon_history(&parent, d, profile, rows.iter().copied());
        replay(&delta, &[enrollment, enrollment, first, exchange]).unwrap();
        assert!(replay(&delta, &[enrollment, exchange, first]).is_err());
        let mut missing = delta.clone();
        missing.entries.remove(2);
        assert!(replay(&missing, &[enrollment, first, exchange]).is_err());
        let mut bad = first.to_vec();
        *bad.last_mut().unwrap() ^= 1;
        assert!(replay(&delta, &[enrollment, &bad, exchange]).is_err());
        let mut early = delta.clone();
        early.entries.truncate(2);
        assert!(replay(&early, &[enrollment, first]).is_err());
        // The native reader must reopen the same signed enrollment, while
        // an unrelated Falcon command cannot install a secondary binding.
        let native = FreshPqHistory {
            network: Hash64::from_bytes(route.header.policy.network_domain),
            profile: LaunchRules { falcon: None, ..*profile },
        };
        native.check(&parent, &early, [enrollment, enrollment, first]).unwrap();
        assert!(native.check(&parent, &early, []).is_err());
        assert!(native.check(&parent, &delta, [enrollment, first, exchange]).is_err());
        let mut changed = enrollment.to_vec();
        *changed.last_mut().unwrap() ^= 1;
        assert!(native.check(&parent, &early, [changed.as_slice()]).is_err());
        native.check(&parent, &edge(), [enrollment]).unwrap();
        let mut expired = edge();
        expired.point = point(9);
        expired.entries[0] = PalwDeltaEntryV2::LastPoint { old: Some(point(7)), new: Some(point(9)) };
        expired.entries.push(delta.entries[1].clone());
        replay(&expired, &[enrollment, first]).unwrap();
        expired.entries.push(delta.entries[2].clone());
        assert!(replay(&expired, &[enrollment, first]).is_err());
    }
}
