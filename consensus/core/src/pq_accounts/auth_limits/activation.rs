//! RFC 0001 §11.7.2 is adopted, not activated. No operator flag, public
//! network name, Falcon registration or current tip selects a new table.
mod legacy_stream;

use super::F003_TX_MAX;
use crate::{
    Hash64,
    config::params::{ForkActivation, Params},
    evm::{F003_VERIFY_GAS, MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK},
    network::NetworkId,
    palw_unified_carrier_and_eligibility_v1::schedule::{ScheduleLimits, SchedulePolicy},
};
use kaspa_hashes::Hash;

#[derive(Clone, Copy, Debug)]
struct Release {
    network: NetworkId,
    genesis: Hash64,
    params: Hash,
    from_daa: u64,
    version: u16,
}
// Scope is the whole source block (native + system + EVM), not an
// individually switchable lane. Only an approved contract can add a row.
const RELEASES: &[Release] = &[];

// spend_shape reads a transaction gas limit, never gas remaining in
// a child. All three legacy PQ witnesses pass through check_pq_request
// and Shanghai CALL execution. Even with empty calldata the transaction
// spends at least 21,000 before F003 can debit the first verification.
// This is a per-transaction ceiling, not a bound on a selected stream.
fn legacy_f003_call_bound(gas_limit: u64) -> u64 {
    gas_limit.saturating_sub(21_000) / F003_VERIFY_GAS
}

// Shanghai charges 3q + floor(q²/512) to reach q 32-byte words in
// one frame. Solve the integer inequality including the floor. At the
// frozen gas ceiling even the linear term rules out a saturated square.
fn legacy_memory_bytes(gas: u64) -> u64 {
    let words = (512 * u128::from(gas) + 511 + 768 * 768).isqrt() - 768;
    (words * 32) as u64
}

// register_versioned_verify debits gas BEFORE Work::charge, even for
// malformed input and value-bearing reverts. OOG before the debit never
// reaches Work. A CALL stipend is covered by its value-transfer cost.
// Refunds cannot replenish the execution budget. SLH dominates both
// legacy schemes in fixed bytes and units, including when disabled.
fn legacy_f003_usage_bound(gas: u64) -> Result<super::Usage, &'static str> {
    if gas > MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK {
        return Err("legacy transaction exceeds the audited EVM gas range");
    }
    let mut bound = super::Usage::default();
    // At most 59 iterations. The byte maximum need not occur at the
    // maximum call count. A parent can reuse its entire memory range
    // for every child without paying expansion a second time.
    for n in 1..=legacy_f003_call_bound(gas) {
        let remaining = gas - 21_000 - n * F003_VERIFY_GAS;
        // A direct precompile invocation terminates the transaction.
        // Its calldata pays at least four gas per byte. Nested CALL and
        // STATICCALL always read their argument from expanded memory.
        let direct = if n == 1 { remaining / 4 } else { 0 };
        let bytes = legacy_memory_bytes(remaining).max(direct);
        let usage = super::Scheme::SlhShake256s.internal_cost(bytes).times(n).map_err(|_| "legacy F003 usage overflow")?;
        bound.checks = usage.checks;
        bound.units = usage.units;
        bound.auth_bytes = bound.auth_bytes.max(usage.auth_bytes);
    }
    Ok(bound)
}

// Admission before a queue permit must not solve the memory bound on
// an untrusted gas value. All wider envelopes retain the original hold.
pub(super) const fn legacy_hold(gas: u64) -> bool {
    gas >= F003_VERIFY_GAS
}

// A coexistence quote is derived from the ORIGINAL gas domain, never
// appended to the old signed message. The largest outer witness must
// fit too, even when the internal ceiling alone looks affordable.
fn legacy_quote(outer: super::Usage, gas: u64) -> Result<super::Declaration, &'static str> {
    let limit = legacy_f003_usage_bound(gas)?;
    if limit.checks > F003_TX_MAX.checks {
        return Err("legacy EVM gas ceiling exceeds eight internal verifications");
    }
    if limit.auth_bytes > F003_TX_MAX.auth_bytes {
        return Err("legacy F003 failed or repeated input ceiling exceeds authorization bytes");
    }
    if limit.units > F003_TX_MAX.units {
        return Err("legacy F003 verification ceiling exceeds authorization units");
    }
    if !outer.add_checked(limit).is_ok_and(|total| total.fits(super::TX_MAX)) {
        return Err("legacy outer and F003 together exceed the transaction allowance");
    }
    Ok(super::Declaration { dynamic: limit, f003: limit })
}

pub(super) fn legacy_limits(outer: super::Usage, gas: u64) -> Result<super::Declaration, &'static str> {
    let quote = legacy_quote(outer, gas)?;
    // This transaction bound does not prove compatibility of the
    // accepted stream, including skipped transactions. Preserve the
    // original conservative hold and the waiting-pool reservation.
    if legacy_hold(gas) {
        return Err("legacy F003 coexistence remains on hold");
    }
    Ok(quote)
}

fn legacy_capacity(gas: u64) -> Result<(), &'static str> {
    // The dual legacy envelope dominates both other outer witnesses.
    legacy_limits(super::dual(), gas).map(drop)
}

// A valid MinimalGC2 source may have a minimal confirmer. Even with
// only two candidates per Job and one distinct execution anchor, the
// source, confirmer and authenticated historical Final belong to three
// distinct evidence sets. This is an admission floor, not the runtime price.
fn minimal_reward_capacity(profile: u16, active: bool, needs_anchor: bool) -> Result<(), &'static str> {
    if profile != crate::palw_gc2::registration::FAULT_STOCK_VERSION || !active || !needs_anchor {
        return Ok(());
    }
    let one_review = 2 * 2 + 1 + 2;
    if !super::Scheme::MlDsa87.cost().times(3 * one_review).is_ok_and(|cost| cost.fits(super::TX_MAX)) {
        return Err("MinimalGC2 source, confirming Work and historical Final exceed AUTH_LIMITS_V1 even at two candidates");
    }
    Ok(())
}

// A funded qualification followed by even one signature (the carrier
// payer or the first C1 vote). This lower bound may refuse an operation,
// never admit one in lieu of opening its complete selected history.
pub(super) fn funded_qualification_floor() -> std::io::Result<()> {
    use crate::palw_state_v2::gc2_dealer_publication::MINIMUM_QUALIFICATION_CHECKS;
    let unit = super::Scheme::MlDsa87.cost();
    if !unit.times(MINIMUM_QUALIFICATION_CHECKS)?.add_checked(unit)?.fits(super::TX_MAX) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "GC2 funded qualification exceeds AUTH_LIMITS_V1"));
    }
    Ok(())
}

// selected_profile closes enrollment, not grants. The signed release
// deadline and original retention interval belong to each accepted
// funding contract. IsolatedDealerDescriptor does not bound them by
// enroll_until_daa. There is no proof of discharge in the release row.
fn dealer_capacity(version: u16, enroll_until: u64, from: u64) -> Result<(), &'static str> {
    if version != 2 {
        return Ok(());
    }
    if funded_qualification_floor().is_err() {
        return Err(if from < enroll_until {
            "new GC2 funded qualifications exceed AUTH_LIMITS_V1"
        } else {
            "GC2 enrollment ended without discharge of prior funded qualifications exceeding AUTH_LIMITS_V1"
        });
    }
    Err("GC2 requires complete funded VSS and certificate replay bounds before AUTH_LIMITS_V1")
}

// with_plan_qualifications resolves BOTH rounds from the selected
// parent. Even on a complaint-free branch, check_qualified needs n-f
// dealers per round and resolve_set verifies n-f Ready rows per dealer.
// This is a lower bound, never a price for a successful execution.
fn bootstrap_capacity(has_plan: bool, initial_recovery: Option<u64>, common_from: Option<u64>) -> Result<(), &'static str> {
    use super::{Scheme, TX_MAX};
    if initial_recovery.is_some_and(|start| common_from.is_none_or(|common| start < common)) {
        // resolve_initial_tb1_recovery blocks dedicated openings once
        // Common starts. A later switch cannot discharge an earlier JRD01
        // obligation that still reopens RDY02 / VSP02 on this branch.
        return Err("dedicated TB1 recovery uses ML-DSA-65 without an AUTH_LIMITS_V1 price");
    }
    if !has_plan {
        return Ok(());
    }
    let unit = Scheme::MlDsa87.cost();
    if !unit.times(2 * 3 * 3).and_then(|votes| votes.add_checked(unit)).is_ok_and(|u| u.fits(TX_MAX)) {
        return Err("TB1PRE01 selected Ready quorum and mandatory input exceed AUTH_LIMITS_V1 before VSS");
    }
    Err("TB1PRE01 also requires bounds for VSS, failed signatures and additional Ready rows")
}

// JRD02 and JRD03 each require EXEC and PANEL, each with at least
// three qualified dealers and three common Ready per dealer. Both
// versions require one paid lifecycle transaction. Every permitted
// input in source::native_input includes at least one ML-DSA-87 check.
fn common_joint_capacity(roles: Option<u64>, recovery: Option<u64>) -> Result<(), &'static str> {
    use super::{Scheme, TX_MAX};
    if roles.is_some()
        && recovery.is_some()
        && !Scheme::MlDsa87
            .cost()
            .times(2 * 3 * 3)
            .and_then(|votes| votes.add_checked(Scheme::MlDsa87.cost()))
            .is_ok_and(|u| u.fits(TX_MAX))
    {
        return Err("common TB1 joint Ready and its required payment do not fit AUTH_LIMITS_V1");
    }
    Ok(())
}

// Creation cannot assume a scored anchor, a retained T13 inventory or
// the selection of a funded parent. Price the full fallback here.
// Nine Ready records suffice for a quorum, but a legal four-dealer cut
// can include every holder for every dealer. checked_opening requires
// max_ready >= 16. The entire cut must fit one operation even before VSS.
const SCHEDULE_CUT_REQUIRED_CAPACITY: u64 = 4 * 2 + ScheduleLimits::FULL_READY_ROWS as u64;

/// A lower bound for one legal full Ready cut, not a charge on the
/// funding transaction or an estimate of an already published quorum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleCreationQuote {
    observed_daa: u64,
    auth_limits_from_daa: Option<u64>,
    full_cut_before_vss: super::Usage,
    operation_limit: super::Usage,
    full_cut_exceeds_limit: bool,
}

fn schedule_cut_price() -> Result<super::Usage, &'static str> {
    super::Scheme::MlDsa87.cost().times(SCHEDULE_CUT_REQUIRED_CAPACITY).map_err(|_| "SCHEDULE qualification price overflow")
}

fn check_full_cut(price: super::Usage) -> Result<(), &'static str> {
    if !price.fits(super::TX_MAX) {
        return Err("SCHEDULE first-child qualification exceeds AUTH_LIMITS_V1 before VSS rechecks");
    }
    // A larger operations limit alone cannot establish the maximum for
    // retransmissions, complaint histories or a concurrent publication.
    Err("SCHEDULE replay requires complete qualification and publication bounds before AUTH_LIMITS_V1")
}

fn schedule_capacity(policy: Option<&SchedulePolicy>) -> Result<(), &'static str> {
    // The approved plan has no sunset. A later activation can also open
    // new rounds. Use the same validated policy as the selected reader.
    if policy.is_some() {
        check_full_cut(schedule_cut_price()?)?;
    }
    Ok(())
}

fn schedule_quote(observed_daa: u64, from: Option<u64>) -> Result<ScheduleCreationQuote, &'static str> {
    let price = schedule_cut_price()?;
    if from.is_some_and(|cut| observed_daa >= cut) {
        check_full_cut(price)?;
    }
    Ok(ScheduleCreationQuote {
        observed_daa,
        auth_limits_from_daa: from,
        full_cut_before_vss: price,
        operation_limit: super::TX_MAX,
        full_cut_exceeds_limit: !price.fits(super::TX_MAX),
    })
}

/// New local work only. An unfunded candidate may not have a selected
/// anchor yet, so checking the configured winner alone is insufficient.
/// A selected tip does not establish the eventual acceptance clock.
pub fn check_schedule_creation(params: &Params, observed_daa: u64) -> Result<ScheduleCreationQuote, &'static str> {
    schedule_quote(observed_daa, scheduled(params)?)
}

// A measured TIR contract with the supplier fence can require a TFO2
// history pledge plus all four roles. V3 wire aliases save bytes on the
// carrier, not verifications. The public TIR owner and family supplier
// gates each remain live even if one starts after the proposed release.
fn family_capacity(public: Option<ForkActivation>, supplier: Option<ForkActivation>, measured: bool) -> Result<(), &'static str> {
    use super::{Scheme, TX_MAX, palw::free_prompt::HISTORY_FAMILY_CHECKS};
    if !measured || [public, supplier].into_iter().any(|at| at.is_none_or(|f| f == ForkActivation::never())) {
        return Ok(());
    }
    if !Scheme::MlDsa87.cost().times(HISTORY_FAMILY_CHECKS + 4 + 1 + 1).is_ok_and(|u| u.fits(TX_MAX)) {
        return Err("TFO2 history and complete family approvals exceed AUTH_LIMITS_V1 with PrefixUse, one export and one funding input");
    }
    // Four roles with history, PrefixUse, one re-export and a single ML-DSA
    // input fit. A second export or another input can exceed the ceiling.
    Err("TFO2 coexistence needs full prefix and funding input capacity before AUTH_LIMITS_V1")
}

// Concrete op12 release probes, all inputs ML-DSA-87. Ordinary validation
// and Full capture each check the locked input and a separate fee input.
const PAYMENT_INPUT_CHECKS: u64 = 2 * 2;
// Quote::close with three original roles, one Open input, no joins and
// a surviving A lock. Check the old R pair, the registration pair and its
// Full input, then one successor pair shared by the raw payment owner.
// The last control (Expire or signed Cancel) is priced separately.
const CONTINUING_POSTER_CHECKS: u64 = PAYMENT_INPUT_CHECKS + 3 + 1 + 2 + (2 + 1) + 2;
const TWO_INPUT_CANCEL_CHECKS: u64 = CONTINUING_POSTER_CHECKS + 2 + 2; // signatures and archived inputs
// Quote::case without relay or joins. Authenticate Result, consent and
// three roles once. Open has one input and BindResult is read in both
// journals. Witness, one ExactFrame and Finish each have one Full input.
// The opening is shared, but the packet is checked in the payment preview,
// rehearsal and application. This lower bound excludes all P votes.
const CASE_PAYMENT_FLOOR: u64 = PAYMENT_INPUT_CHECKS + (2 + 3) + (1 + 2) + 3 + 1 + 3;

// Object 176 is selected only by the joint Assignment and Positive
// fences. They have no sunset. An earlier cut can therefore have open
// rights at the new boundary, and a later cut can create them afterwards.
// Neither case is permission to rewrite the old acceptance contract.
fn assignment_capacity(court: ForkActivation, assignment: ForkActivation, relay: ForkActivation) -> Result<(), &'static str> {
    use super::{Scheme, TX_MAX};
    if court == ForkActivation::never() || assignment == ForkActivation::never() {
        return Ok(());
    }
    let fits = |checks| Scheme::MlDsa87.cost().times(checks).is_ok_and(|usage| usage.fits(TX_MAX));
    if relay != ForkActivation::never() && !fits(TWO_INPUT_CANCEL_CHECKS) {
        return Err("Assignment op12 continuing R exceeds AUTH_LIMITS_V1 after a two-input Cancel");
    }
    if !fits(CASE_PAYMENT_FLOOR) {
        return Err("Assignment op12 Case settlement with Witness, ExactFrame and Finish exceeds AUTH_LIMITS_V1 before P votes");
    }
    // Larger ceilings would still need exact variable-length replay
    // and P vote pricing above the current rejection floors.
    Err("Assignment Case replay and P votes need capacity before AUTH_LIMITS_V1")
}

// Execution knows only the original Genesis. Reject ambiguous rows at
// configuration time as well, even if they have different network names.
fn release(rows: &[Release], genesis: Hash64) -> Result<Option<Release>, &'static str> {
    let mut matches = rows.iter().filter(|r| r.genesis == genesis);
    let Some(row) = matches.next().copied() else { return Ok(None) };
    if matches.next().is_some() || row.version != 1 || row.from_daa == u64::MAX {
        return Err("ambiguous, unsupported or disabled AUTH_LIMITS_V1 release");
    }
    Ok(Some(row))
}

/// Execution receives the selected network's Genesis after normal
/// parameter validation. A lookup cannot authorize a new envelope by itself.
pub(super) fn boundary(genesis: Hash64) -> Option<u64> {
    let row = release(RELEASES, genesis).ok()??;
    let from = misaka_pq_auth::evm::metered::boundary(genesis, crate::evm::EVM_CHAIN_ID)?;
    (from == row.from_daa && legacy_capacity(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK).is_ok()).then_some(from)
}

pub fn scheduled(params: &Params) -> Result<Option<u64>, &'static str> {
    let Some(row) = release(RELEASES, params.genesis.hash)? else {
        if misaka_pq_auth::evm::metered::boundary(params.genesis.hash, crate::evm::EVM_CHAIN_ID).is_some() {
            return Err("metered EVM format without an approved AUTH_LIMITS_V1 release");
        }
        return Ok(None);
    };
    if row.network != params.net
        || row.params != params.consensus_params_id()
        || params.evm_activation_daa_score > row.from_daa
        || crate::pq_accounts::fresh_falcon_profile(params).is_none_or(|p| {
            p.activation_daa > row.from_daa
                || p.falcon.is_none_or(|schedule| {
                    schedule.genesis != row.genesis
                        || !misaka_pq_auth::evm::metered::matches_schedule(schedule, crate::evm::EVM_CHAIN_ID, row.from_daa)
                })
        })
    {
        return Err("AUTH_LIMITS_V1 requires one approved fresh network, genesis, parameters and boundary");
    }
    if let Some(profile) = params.isolated_gc2_profile() {
        let manifest = profile.manifest();
        minimal_reward_capacity(
            manifest.version,
            params.palw_fast_final600_at(u64::MAX - 1).is_some(),
            manifest.confirmation_depth != 0,
        )?;
        dealer_capacity(manifest.version, manifest.dealer.enroll_until_daa, row.from_daa)?;
    }
    family_capacity(
        params.palw_tir_public_conviction_v1_fence(),
        params.palw_court_family_supplier_v1,
        params.palw_tir_frame_cost_v1.is_some(),
    )?;
    assignment_capacity(
        params.palw_positive_court_v2.as_ref().map_or(ForkActivation::never(), |f| f.activation),
        params.palw_positive_assignment_v2.as_ref().map_or(ForkActivation::never(), |f| f.activation),
        params.palw_positive_funding_relay_v2.as_ref().map_or(ForkActivation::never(), |f| f.activation),
    )?;
    // The pin can start after this boundary. The configured plan ID
    // does not establish expiry of the Ready window on a selected branch.
    // u64::MAX is the disabled fork sentinel.
    bootstrap_capacity(
        params.palw_tb1_bootstrap_plan_at(u64::MAX - 1).is_some(),
        params.palw_t12_initial_recovery_cut(),
        params.palw_tb1_common_roles_cut(),
    )?;
    schedule_capacity(params.palw_winner_schedule_policy().as_ref())?;
    common_joint_capacity(params.palw_tb1_common_roles_cut(), params.palw_common_recovery_cut())?;
    legacy_stream::capacity(params)?;
    legacy_capacity(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK)?;
    if boundary(params.genesis.hash) != Some(row.from_daa) {
        return Err("AUTH_LIMITS_V1 missing or ambiguous metered EVM contract");
    }
    Ok(Some(row.from_daa))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_family_requires_both_active_owners_and_measured_tir_before_holding_release() {
        let early = Some(ForkActivation::always());
        let later = Some(ForkActivation::new(700));
        for absent in [None, Some(ForkActivation::never())] {
            assert!(family_capacity(absent, early, true).is_ok());
            assert!(family_capacity(early, absent, true).is_ok());
        }
        assert!(family_capacity(early, early, false).is_ok());
        for (public, supplier) in [(early, early), (early, later), (later, early)] {
            assert!(family_capacity(public, supplier, true).unwrap_err().contains("full prefix and funding input capacity"));
        }
    }

    #[test]
    fn assignment_release_preserves_owner_and_relay_checks_across_different_cuts() {
        let off = ForkActivation::never();
        let first = ForkActivation::always();
        let later = ForkActivation::new(41);
        assert_eq!(assignment_capacity(first, off, later), Ok(()));
        assert_eq!(assignment_capacity(off, later, first), Ok(()));
        assert_eq!(assignment_capacity(off, off, off), Ok(()));
        for start in [first, later] {
            assert!(assignment_capacity(first, start, off).unwrap_err().contains("Case settlement"));
            assert!(assignment_capacity(first, start, later).unwrap_err().contains("continuing R"));
        }
    }

    #[test]
    fn assignment_release_distinguishes_shared_close_from_extra_inputs_and_case_replay() {
        use super::super::{BLOCK_MAX, Scheme, TX_MAX};
        let ml = Scheme::MlDsa87.cost();
        // Without R, Cancel reopens three roles, Open and Cancel inputs
        // and the two cancellation signatures exactly once.
        let cooperative = ml.times(PAYMENT_INPUT_CHECKS + 3 + 1 + 1 + 2).unwrap();
        assert_eq!(cooperative.checks, 11);
        assert!(cooperative.fits(TX_MAX));
        let expired = ml.times(CONTINUING_POSTER_CHECKS + 1).unwrap();
        let cancelled = expired.add_checked(ml.times(2).unwrap()).unwrap();
        assert_eq!(expired.checks, 16);
        assert_eq!(cancelled.checks, 18);
        assert!(expired.fits(TX_MAX) && cancelled.fits(TX_MAX));
        let extra_input = ml.times(TWO_INPUT_CANCEL_CHECKS).unwrap();
        assert_eq!(extra_input, cancelled.add_checked(ml).unwrap());
        for probe in [extra_input, ml.times(CASE_PAYMENT_FLOOR).unwrap()] {
            assert_eq!(probe.checks, 19);
            assert_eq!(probe.auth_bytes, 137_161);
            assert!(probe.checks <= TX_MAX.checks && probe.units <= TX_MAX.units);
            assert!(probe.auth_bytes > TX_MAX.auth_bytes && !probe.fits(TX_MAX) && probe.fits(BLOCK_MAX));
        }
    }

    #[test]
    fn schedule_first_child_cannot_split_its_two_roster_reads_and_ready_quorum() {
        use super::super::{BLOCK_MAX, Scheme, TX_MAX};
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlan;
        let (mut policy, plans) = SchedulePlan::two_publication_plans_for_tests();
        assert!(plans.iter().all(|plan| plan.limits().max_ready >= 16));
        let signature = Scheme::MlDsa87.cost();
        let roster = signature.times(8).unwrap();
        let ready = signature.times(9).unwrap();
        assert!(roster.add_checked(ready).unwrap().fits(TX_MAX));
        // The old double-read would reject even the smallest quorum.
        assert!(!roster.add_checked(roster).unwrap().add_checked(ready).unwrap().fits(TX_MAX));
        // A T13 parent authenticated on funding leaves room for the full
        // Ready cut but does not promise that all VSS histories will fit.
        let qualified = signature.times(16).unwrap();
        assert!(qualified.fits(TX_MAX));
        assert!(qualified.add_checked(signature.times(2).unwrap()).unwrap().fits(TX_MAX));
        assert!(!qualified.add_checked(signature.times(3).unwrap()).unwrap().fits(TX_MAX));
        let cut = roster.add_checked(qualified).unwrap();
        assert_eq!(cut, signature.times(SCHEDULE_CUT_REQUIRED_CAPACITY).unwrap());
        assert!(cut.fits(BLOCK_MAX));
        assert!(cut.checks <= TX_MAX.checks && cut.units <= TX_MAX.units && cut.auth_bytes > TX_MAX.auth_bytes);
        assert_eq!(schedule_capacity(None), Ok(()));
        for from in [1, 100] {
            policy.activation_daa = from;
            assert!(schedule_capacity(Some(&policy)).unwrap_err().contains("first-child"));
        }
    }

    #[test]
    fn schedule_creation_prices_unanchored_plans_without_applying_a_future_or_missing_release() {
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlan;
        let (mut candidate, _) = SchedulePlan::two_publication_plans_for_tests();
        candidate.plan_anchor = Hash64::default();
        // No winner yet, but an independently supplied proposal still
        // has the same qualification requirement as the eventual plan.
        assert!(schedule_capacity(None).is_ok());
        let quote = check_schedule_creation(&crate::config::params::MAINNET_PARAMS, u64::MAX).unwrap();
        assert_eq!(quote.auth_limits_from_daa, None);
        assert_eq!(quote.full_cut_before_vss.checks, 24);
        assert_eq!(quote.full_cut_before_vss.auth_bytes, 173_256);
        assert_eq!(quote.operation_limit.auth_bytes, 131_072);
        assert!(quote.full_cut_exceeds_limit);
        let parent = schedule_quote(49, Some(50)).unwrap();
        assert_eq!(parent.full_cut_before_vss, quote.full_cut_before_vss);
        let held = schedule_capacity(Some(&candidate)).unwrap_err();
        for observed in [50, 51, u64::MAX] {
            assert_eq!(schedule_quote(observed, Some(50)), Err(held));
        }
    }

    #[test]
    fn schedule_diagnostic_separates_the_observed_point_from_full_ready_capacity() {
        let now = schedule_quote(29, None).unwrap();
        let later = schedule_quote(29, Some(30)).unwrap();
        let displayed = serde_json::to_value(later).unwrap();
        assert_eq!(displayed["observedDaa"], 29);
        assert_eq!(displayed["authLimitsFromDaa"], 30);
        assert_eq!(displayed["fullCutBeforeVss"]["authBytes"], 173_256);
        assert_eq!(displayed["operationLimit"]["authBytes"], 131_072);
        assert_eq!(displayed["fullCutExceedsLimit"], true);
        let inactive = serde_json::to_value(now).unwrap();
        assert!(inactive["authLimitsFromDaa"].is_null());
        assert_eq!(inactive["fullCutBeforeVss"], displayed["fullCutBeforeVss"]);
    }

    #[test]
    fn legacy_preparation_cannot_split_the_two_selected_ready_quorums_from_its_input() {
        use super::super::{BLOCK_MAX, Scheme, TX_MAX};
        let signature = Scheme::MlDsa87.cost();
        let ready = signature.times(2 * 3 * 3).unwrap();
        assert!(ready.fits(TX_MAX));
        let paid = ready.add_checked(signature).unwrap();
        assert!(paid.fits(BLOCK_MAX));
        assert_eq!(paid.auth_bytes, 137_161);
        assert!(paid.checks <= TX_MAX.checks && paid.units <= TX_MAX.units && !paid.fits(TX_MAX));
        assert_eq!(bootstrap_capacity(false, None, None), Ok(()));
        assert!(bootstrap_capacity(true, None, None).unwrap_err().contains("TB1PRE01"));
        assert_eq!(bootstrap_capacity(false, Some(90), Some(89)), Ok(()));
        assert_eq!(bootstrap_capacity(false, Some(90), Some(90)), Ok(()));
        assert!(bootstrap_capacity(false, Some(90), Some(91)).is_err());
        for pinned in [false, true] {
            assert!(bootstrap_capacity(pinned, Some(90), None).unwrap_err().contains("ML-DSA-65"));
        }
    }

    #[test]
    fn release_preserves_each_common_ready_even_if_both_rounds_share_holders() {
        assert!(common_joint_capacity(Some(50), Some(55)).is_err());
        assert_eq!(common_joint_capacity(Some(50), None), Ok(()));
        assert_eq!(common_joint_capacity(None, Some(55)), Ok(()));
        assert_eq!(common_joint_capacity(None, None), Ok(()));
    }
    #[test]
    fn release_accounts_for_minimal_source_confirmer_and_historical_final() {
        assert!(minimal_reward_capacity(1, true, true).is_ok());
        assert!(minimal_reward_capacity(2, false, true).is_ok());
        assert!(minimal_reward_capacity(2, true, false).is_ok());
        assert!(minimal_reward_capacity(2, true, true).is_err());
        let floor = super::super::Scheme::MlDsa87.cost().times(21).unwrap();
        assert_eq!(floor.auth_bytes, 151_599);
        assert!(floor.checks <= super::super::TX_MAX.checks && floor.units <= super::super::TX_MAX.units);
        assert!(floor.auth_bytes > super::super::TX_MAX.auth_bytes);
    }

    #[test]
    fn release_cannot_schedule_new_funded_dealers_without_qualification_capacity() {
        assert!(dealer_capacity(2, 150, 149).unwrap_err().contains("new GC2"));
        for from in [150, 151] {
            assert!(dealer_capacity(2, 150, from).unwrap_err().contains("prior funded"));
        }
        assert_eq!(dealer_capacity(1, 150, 149), Ok(()));
    }
    #[test]
    fn original_genesis_has_one_execution_and_admission_release_or_none() {
        let p = &crate::config::params::MAINNET_PARAMS;
        let genesis = p.genesis.hash;
        let row = Release { network: p.net, genesis, params: p.consensus_params_id(), from_daa: 50, version: 1 };
        assert_eq!(release(&[row], genesis).unwrap().unwrap().from_daa, 50);
        assert!(release(&[row], Hash64::from_u64_word(17)).unwrap().is_none());
        let other = Release { network: crate::config::params::DEVNET_PARAMS.net, ..row };
        assert!(release(&[row, other], genesis).is_err());
        assert!(release(&[Release { version: 2, ..row }], genesis).is_err());
        assert!(release(&[Release { from_daa: u64::MAX, ..row }], genesis).is_err());
        assert_eq!(boundary(genesis), None);
    }

    #[test]
    fn legacy_inner_work_shares_outer_and_block_limits_without_unlocking_wide_calls() {
        use super::super::{Block, F003_BLOCK_MAX, Scheme, dual};
        let gas = |words: u64| 21_000 + F003_VERIFY_GAS + 3 * words + words * words / 512;
        let falcon = Scheme::Falcon512.cost();
        let large = legacy_quote(falcon, gas(3072)).unwrap();
        assert_eq!(large.dynamic.auth_bytes, 98_304);
        assert!(legacy_quote(dual(), gas(3072)).unwrap_err().contains("together"));
        assert!(legacy_limits(falcon, gas(3072)).unwrap_err().contains("on hold"));
        // Synthetic reservation only. No active network admits these calls.
        let quote = legacy_quote(falcon, gas(2048)).unwrap();
        assert_eq!(quote.dynamic, quote.f003);
        assert_eq!(quote.f003.auth_bytes * 8, F003_BLOCK_MAX.auth_bytes);
        let mut meter = Block::default();
        for _ in 0..8 {
            meter.reserve(falcon, quote).unwrap().finish().unwrap();
        }
        let used = falcon.add_checked(quote.dynamic).unwrap().times(8).unwrap();
        assert_eq!(meter.used(), used);
        assert!(meter.reserve(falcon, quote).is_err());
        assert_eq!(meter.used(), used);
    }

    #[test]
    fn legacy_f003_bound_debits_one_intrinsic_without_relaxing_the_hold() {
        for n in [1, F003_TX_MAX.checks, F003_TX_MAX.checks + 1] {
            let floor = 21_000 + n * F003_VERIFY_GAS;
            assert_eq!(legacy_f003_call_bound(floor - 1), n - 1);
            assert_eq!(legacy_f003_call_bound(floor), n);
            assert!(legacy_capacity(floor - 1).is_err());
            assert!(legacy_capacity(floor).is_err());
        }
        assert_eq!(legacy_f003_call_bound(0), 0);
        assert_eq!(legacy_f003_call_bound(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK), 59);
    }
    #[test]
    fn failed_f003_input_bound_includes_word_rounding_reverts_and_reused_memory() {
        use super::super::{Scheme, Usage};
        for words in [1u64, 22, 23, 4096, 70_715] {
            let price = words * 3 + words * words / 512;
            assert_eq!(legacy_memory_bytes(price - 1), 32 * (words - 1));
            assert_eq!(legacy_memory_bytes(price), 32 * words);
        }
        let first = 21_000 + F003_VERIFY_GAS;
        assert_eq!(legacy_f003_usage_bound(first - 1), Ok(Usage::default()));
        assert_eq!(legacy_f003_usage_bound(first), Ok(Scheme::SlhShake256s.cost()));
        let two = first + F003_VERIFY_GAS + 3 * 4096 + 4096 * 4096 / 512;
        let repeated = Scheme::MlDsa87.internal_cost(4096 * 32).times(2).unwrap();
        assert!(repeated.fits(legacy_f003_usage_bound(two).unwrap()));
        assert!(legacy_capacity(two).unwrap_err().contains("bytes"));
        // Maximum bytes at 40 uses, maximum units at 59.
        let bound = legacy_f003_usage_bound(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK).unwrap();
        assert_eq!(bound, Usage { checks: 59, auth_bytes: 40 * 70_715 * 32, units: 59 * 32 });
        assert!(legacy_f003_usage_bound(u64::MAX).is_err());
    }
    #[test]
    fn release_never_reinterprets_wide_legacy_f003_as_zero() {
        assert!(legacy_capacity(F003_VERIFY_GAS - 1).is_ok());
        assert!(legacy_capacity(F003_VERIFY_GAS).is_err());
        assert!(legacy_capacity(MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK).is_err());
        assert_eq!(scheduled(&crate::config::params::MAINNET_PARAMS), Ok(None));
    }
}
