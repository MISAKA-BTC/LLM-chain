//! Synthetic wire contracts. These never install a network or choose public policy.
use super::{
    profile::Gc2Profile,
    public_activation::{self as p2, PublicActivationV1, PublicAdoptionV2},
    public_court_activation_v1::{self as court, PublicCourtActivationV1},
    public_minimal_activation_v1::{self as minimal, PublicMinimalActivationV1},
};
use crate::{
    Hash64,
    network::{NetworkId, NetworkType},
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1},
};

pub(crate) fn chain() -> (PublicCourtActivationV1, PublicActivationV1, PublicMinimalActivationV1) {
    let (_, mut stage) = court::fixture();
    let (mut public, mut value) = minimal::fixture();
    let genesis = Hash64::from_u64_word(9821);
    let network =
        crate::palw_attempt_v2::palw_network_domain_v2_for(NetworkId::new(NetworkType::Mainnet).to_string().as_bytes(), Some(genesis));
    stage.version = court::MAINNET_VERSION;
    stage.genesis = genesis;
    stage.network = network;
    stage.profile.network = network;
    stage.recovery_ruleset = PublicCourtActivationV1::mainnet_recovery_scope(stage.recovery_ruleset, Hash64::from_u64_word(81));
    stage.validate().unwrap();
    public.version = p2::MAINNET_VERSION;
    public.rules.version = public.version;
    public.manifest.network = network;
    public.manifest.genesis = genesis;
    public.rules.shared = stage.shared;
    public.rules.court = stage.court;
    public.rules.court.from_daa = public.manifest.activation_daa;
    let adoption = public.adoption_v2.as_mut().unwrap();
    adoption.funding_calendar_id =
        PublicAdoptionV2::mainnet_funding_calendar_id(adoption.calendar, public.manifest.dealer.capacity_policy, network, genesis)
            .unwrap();
    public.validate_court_stage(&stage).unwrap();
    value.common.version = minimal::MAINNET_VERSION;
    value.common.genesis = genesis;
    value.common.network = network;
    value.common.profile = stage.profile;
    value.common.schedule = stage.schedule;
    value.common.base_profile_id = public.manifest.contract_id().unwrap();
    value.prior_public_activation_id = public.id().unwrap();
    value.validate_for_public(&public).unwrap();
    (stage, public, value)
}

pub(crate) fn market_exec_chain() -> (PublicCourtActivationV1, PublicActivationV1, PublicMinimalActivationV1) {
    let stage = crate::palw_state_v2::moe3_order::fixture_market_stage();
    let (_, public, mut value) = chain();
    value.common.version = minimal::MAINNET_EXEC_VERSION;
    value.common.profile = stage.profile;
    value.common.schedule = stage.schedule;
    (stage, public, value)
}

pub(crate) fn market_exec_profile() -> Gc2Profile {
    let (stage, public, value) = market_exec_chain();
    Gc2Profile::from_public_activation(public).unwrap().with_public_minimal_and_court(value, Some(&stage)).unwrap()
}

#[test]
fn exec_needs_the_explicit_later_market_contract_and_preserves_both_predecessors() {
    let (stage, public, value) = market_exec_chain();
    let base = Gc2Profile::from_public_activation(public).unwrap();
    let active = market_exec_profile();
    let cut = value.activation_daa;
    assert!(cut > public.manifest.activation_daa);
    assert_eq!(active.id(), base.id());
    assert_eq!(active.without_public_minimal_activation(), base);
    assert_eq!(base.exec_annex_activation_daa(), None);
    assert_eq!(active.exec_annex_activation_daa(), Some(cut));
    assert!(!active.exec_annex_at(cut - 1));
    assert!(active.exec_annex_at(cut));
    assert!(active.exec_annex_at(u64::MAX));
    assert!(active.manifest().exec_annex.is_none());
    assert!(base.with_public_minimal_activation(value).is_err());
    assert!(value.market_exec_holds(&crate::config::params::MAINNET_PARAMS).is_err());
    let mut foreign = value;
    foreign.prior_public_activation_id = Hash64::from_u64_word(79);
    assert!(base.with_public_minimal_and_court(foreign, Some(&stage)).is_err());
    let mut narrowed = public;
    narrowed.manifest.history.max_merge_groups = 1;
    let mut limited = value;
    limited.prior_public_activation_id = narrowed.id().unwrap();
    limited.common.base_profile_id = narrowed.manifest.contract_id().unwrap();
    assert!(limited.validate_for_public(&narrowed).is_err());
    assert!(base.with_public_minimal_and_court(value, Some(&chain().0)).is_err());
    let mut different = stage;
    different.market.as_mut().unwrap().tx.permits += 1;
    assert!(base.with_public_minimal_and_court(value, Some(&different)).is_err());

    let mut old = value;
    old.common.version = minimal::MAINNET_VERSION;
    let legacy = base.with_public_minimal_activation(old).unwrap();
    assert!(!legacy.exec_annex_at(u64::MAX));
    assert!(legacy.with_public_minimal_and_court(value, Some(&stage)).is_err());
    assert_ne!(value.id().unwrap(), old.id().unwrap());
    let mut bytes = value.to_bytes().unwrap();
    assert_eq!(PublicMinimalActivationV1::from_bytes(&bytes).unwrap(), value);
    let mut frame = NativeWireReaderV1::new(&bytes[8..], (bytes.len() - 8) as u64);
    PublicMinimalActivationV1::scan_native_wire_v1(&mut frame).unwrap();
    assert_eq!(frame.remaining(), 0);
    bytes[..8].copy_from_slice(&old.to_bytes().unwrap()[..8]);
    assert!(PublicMinimalActivationV1::from_bytes(&bytes).is_err());
    let mut t12 = minimal::fixture().1;
    t12.common.version = minimal::MAINNET_EXEC_VERSION;
    assert!(t12.validate().is_err());
}

#[test]
fn realtime_exec_reopens_only_the_matching_annex_schedule_and_tx_budget() {
    let (stage, public, value) = market_exec_chain();
    let active = market_exec_profile();
    let base = Gc2Profile::from_public_activation(public).unwrap();
    let cut = value.activation_daa;
    let tx = stage.market.unwrap().tx;
    let schedule = value.schedule;
    let applies = |profile: Gc2Profile, at, genesis, network, policy, budget| {
        profile.exec_terms_match(at, genesis, network, &policy, &budget)
    };
    for (profile, at, expected) in [
        (active, cut - 1, false),
        (active, cut, true),
        (active, cut + 1, true),
        (base, cut, false),
        (active, cut, true),
    ] {
        assert_eq!(applies(profile, at, value.genesis, value.network, schedule, tx), expected);
    }
    assert!(!applies(active, cut, Hash64::default(), value.network, schedule, tx));
    assert!(!applies(active, cut, value.genesis, Hash64::default(), schedule, tx));
    let mut altered = schedule;
    altered.plan_anchor = Hash64::default();
    assert!(!applies(active, cut, value.genesis, value.network, altered, tx));
    let mut other = tx;
    other.permits += 1;
    assert!(!applies(active, cut, value.genesis, value.network, schedule, other));
}

#[test]
fn mainnet_descriptors_roundtrip_only_in_their_own_envelopes() {
    let (stage, public, value) = chain();
    let (legacy, previous) = minimal::fixture();
    let (_, old_stage) = court::fixture();
    macro_rules! check_wire {
        ($ty:ty, $new:expr, $old:expr) => {{
            let mut bytes = $new.to_bytes().unwrap();
            let mut old = $old.to_bytes().unwrap();
            assert_eq!(<$ty>::from_bytes(&bytes).unwrap(), $new);
            assert_eq!(<$ty>::from_bytes(&old).unwrap(), $old);
            assert_ne!($new.id().unwrap(), $old.id().unwrap());
            let mut frame = NativeWireReaderV1::new(&bytes[8..], (bytes.len() - 8) as u64);
            <$ty>::scan_native_wire_v1(&mut frame).unwrap();
            assert_eq!(frame.remaining(), 0);
            bytes[..8].swap_with_slice(&mut old[..8]);
            assert!(<$ty>::from_bytes(&bytes).is_err());
            assert!(<$ty>::from_bytes(&old).is_err());
        }};
    }
    check_wire!(PublicCourtActivationV1, stage, old_stage);
    check_wire!(PublicActivationV1, public, legacy);
    check_wire!(PublicMinimalActivationV1, value, previous);
}

#[test]
fn mainnet_p2_binds_the_calendar_and_exact_predecessor() {
    let (stage, public, value) = chain();
    let (prior, t12) = court::fixture();
    assert!(stage.validate_against_params(&prior).is_err());
    assert!(public.adopt(&prior).is_err());
    assert!(public.validate_court_stage(&t12).is_err());
    let mut stale = public;
    stale.adoption_v2.as_mut().unwrap().funding_calendar_id =
        PublicAdoptionV2::funding_calendar_id(public.adoption_v2.unwrap().calendar, public.manifest.dealer.capacity_policy).unwrap();
    assert!(stale.id().is_err());
    let mut altered = stage;
    altered.shared.io_available -= 1;
    assert!(public.validate_court_stage(&altered).is_err());
    let mut substituted = public;
    substituted.rules.first_assignment = Hash64::from_u64_word(9822);
    assert!(value.validate_for_public(&substituted).is_err());
    let profile = Gc2Profile::from_public_activation(public).unwrap().with_public_minimal_activation(value).unwrap();
    assert_eq!(profile.public_activation(), Some(public));
    assert_eq!(profile.public_minimal_activation_at(value.activation_daa - 1), None);
    assert_eq!(profile.public_minimal_activation_at(value.activation_daa), Some(value));
}
