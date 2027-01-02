//! **The fold of RFC-0018's `SecurityCertified` (Gate C, adopted 2026-10-15)** — kernel-route aux 136; the policy, rows and pure rules
//! are `crate::palw_security_certification_v1`. A child module of `palw_state_v2`, like RFC-0017's eligibility fold.
//!
//! ```text
//! commit_at_final_v1                 at a governed claim's Final: the certification row (claim, producer, pool cut at this DAA)
//! hold_issuance_reward_at_final_v1   the issuance-funded reward leg is HELD in the row (paid only at SecurityCertified)
//! try_attest_claim_certification_v1  inner 75 naming a certification id: one drawn bond's verdict on the claim
//! sweep_security_certification_v1    anchor → draw (global pool, epoch capacity) → verdict → on SecurityCertified: the claim's
//!                                    consensus credit (safe weight, settled anchor, the held reward); on failure the held reward
//!                                    is never named; decided rows retire with their claim
//! ```
//!
//! Every entry is a no-op below `palw_independently_work_certified_v1` (keyed on the claim's acceptance DAA for the claim hooks, on the
//! block's DAA for the sweep and the attestation). Consensus credit is added in exactly one place — the sweep's certification — and
//! every re-derivation reads the same frozen row through `palw_independently_work_certified_v1`.

use super::*;
use crate::palw_kernel_route_v1::palw_kernel_bond_id_v1;
use crate::palw_model_eligibility_v1::{
    PalwEligibilityAttestationRowV1, PalwEligibilityAttestationV1, PalwEligibilityVerdictV1, PalwEligibilityVerifierV1,
};
use crate::palw_security_certification_v1::*;

fn refuse(why: impl Into<String>) -> PalwStateV2Error {
    PalwStateV2Error::KernelRouteRefused(why.into())
}

fn row_of<T: borsh::BorshDeserialize>(state: &PalwChainStateV2, key: &[u8]) -> Option<T> {
    state.kernel_route.as_ref()?.aux_row::<T>(PALW_SECURITY_CERTIFICATION_TABLE_V1, key)
}

fn write_row<T: borsh::BorshSerialize>(
    builder: &mut TransitionBuilder<'_>,
    key: Vec<u8>,
    row: Option<&T>,
) -> Result<(), PalwStateV2Error> {
    builder.write_kernel_row(
        PALW_SECURITY_CERTIFICATION_TABLE_V1,
        key,
        row.map(|r| borsh::to_vec(r).expect("a certification row serializes")),
    )?;
    Ok(())
}

fn policy_governing_claim(builder: &TransitionBuilder<'_>, claim: &PalwClaimStateV2) -> Option<PalwSecurityCertificationPolicyV1> {
    let mirror = builder.params.rfc0018_v1()?;
    mirror.gate_c_governs(claim.accepted_daa).then_some(mirror.certification)
}

/// **The commit** at a governed claim's `Final` (idempotent): the claim, its producer and the pool cut are fixed here; the draw waits
/// for a seed anchor strictly later than the one recorded now. Counted against the class (one attempt per claim, never retried).
pub(super) fn commit_at_final_v1(
    builder: &mut TransitionBuilder<'_>,
    claim_id: &Hash64,
    claim: &PalwClaimStateV2,
    final_daa: u64,
) -> Result<(), PalwStateV2Error> {
    if policy_governing_claim(builder, claim).is_none() {
        return Ok(());
    }
    let id = palw_certification_id_v1(claim_id);
    let key = certification_claim_key_v1(&id);
    if row_of::<PalwClaimCertificationRowV1>(&builder.state, &key).is_some() {
        return Ok(());
    }
    // The rows live in the kernel route: create its header if this is its first row (`ensure_route_header` reads the DAA only).
    let at = PalwBlockContextV2 { block: Hash64::default(), daa_score: final_daa, blue_score: 0, subsidy: 0 };
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, &at)?;
    let bond = builder.state.bonds.get(&claim.bond).ok_or(PalwStateV2Error::MissingBond(claim.bond))?;
    let row = PalwClaimCertificationRowV1 {
        claim: claim_id.as_bytes(),
        class_id: claim.class_id.as_bytes(),
        producer_bond: palw_kernel_bond_id_v1(&claim.bond),
        producer_principal: bond.operator_id.as_bytes(),
        attempt: matches!(claim.source, PalwClaimSourceV2::Attempt),
        final_daa,
        committed_daa: final_daa,
        committed_span: builder.state.round_seed_anchor.as_ref().map(|anchor| anchor.span).unwrap_or(0),
        anchor: None,
        draws: Vec::new(),
        drawn_daa: 0,
        deadline_daa: 0,
        attestations: Vec::new(),
        held_reward: 0,
        payout_payload: bond.payout_payload.as_bytes(),
        outcome: None,
    };
    write_row(builder, key, Some(&row))?;
    let class_key = certification_class_key_v1(&row.class_id);
    let mut counters = row_of::<PalwCertificationClassRowV1>(&builder.state, &class_key).unwrap_or_default();
    counters.committed = counters.committed.saturating_add(1);
    write_row(builder, class_key, Some(&counters))?;
    Ok(())
}

/// **The commit of an owning39 MINING claim** (RFC-0002 §II.14): the same row, pool cut, anchor floor and counters as a chain
/// claim's, under the `'V'` prefix. Refused (not skipped) where Gate C does not govern: a native mining claim has no uncertified
/// path to consensus credit, so committing it outside the fence would only create a claim that can never decide.
pub(super) fn commit_native_mining_v39(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    mining_claim: &Hash64,
    model: &Hash64,
    producer: &PalwBondKeyV2,
    final_daa: u64,
) -> Result<(), PalwStateV2Error> {
    let mirror = builder.params.rfc0018_v1().copied().ok_or_else(|| refuse("native39 mining requires RFC-0018 Gate C in force"))?;
    if !mirror.gate_c_governs(ctx.daa_score) {
        return Err(refuse("native39 mining requires RFC-0018 Gate C to govern its acceptance"));
    }
    let id = palw_native_certification_id_v39(mining_claim);
    let key = certification_native_key_v39(&id);
    if row_of::<PalwClaimCertificationRowV1>(&builder.state, &key).is_some() {
        return Err(refuse("native39 mining claim already committed for certification"));
    }
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, ctx)?;
    let bond = builder.state.bonds.get(producer).ok_or(PalwStateV2Error::MissingBond(*producer))?;
    let row = PalwClaimCertificationRowV1 {
        claim: mining_claim.as_bytes(),
        class_id: model.as_bytes(),
        producer_bond: palw_kernel_bond_id_v1(producer),
        producer_principal: bond.operator_id.as_bytes(),
        attempt: false,
        final_daa,
        committed_daa: ctx.daa_score,
        committed_span: builder.state.round_seed_anchor.as_ref().map(|anchor| anchor.span).unwrap_or(0),
        anchor: None,
        draws: Vec::new(),
        drawn_daa: 0,
        deadline_daa: 0,
        attestations: Vec::new(),
        held_reward: 0,
        payout_payload: bond.payout_payload.as_bytes(),
        outcome: None,
    };
    write_row(builder, key, Some(&row))?;
    let class_key = certification_class_key_v1(&row.class_id);
    let mut counters = row_of::<PalwCertificationClassRowV1>(&builder.state, &class_key).unwrap_or_default();
    counters.committed = counters.committed.saturating_add(1);
    write_row(builder, class_key, Some(&counters))?;
    Ok(())
}

/// Install the independent certification commit in the same journal as the
/// successful FOW1 Final. No draw or payment is made here.
pub(super) fn commit_fow1_final_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    finality: &super::qf1_terminal_court::Fow1SuccessfulFinalV1,
) -> Result<(), PalwStateV2Error> {
    if !builder.params.rfc0018_v1().is_some_and(|mirror| mirror.gate_c_governs(ctx.daa_score)) {
        return Err(refuse("FOW1 Final requires independent Gate C"));
    }
    let subject = &finality.subject;
    let key = certification_fow1_key_v1(subject.id());
    if row_of::<PalwClaimCertificationRowV1>(&builder.state, &key).is_some() {
        return Err(refuse("FOW1 certification already committed"));
    }
    let producer = &subject.producer().ok_or_else(|| refuse("FOW1 Original lacks producer consent"))?;
    let bond = builder.state.bonds.get(producer).ok_or(PalwStateV2Error::MissingBond(*producer))?;
    if !matches!(bond.status, PalwBondStatusV2::Active) {
        return Err(refuse("FOW1 Final has no active producer"));
    }
    use crate::palw_tb1::exec_registration::bonded_beneficiary;
    if bonded_beneficiary(producer, bond.payout_payload) != subject.beneficiary {
        return Err(refuse("FOW1 producer or payout differs from signed EXEC beneficiary"));
    }
    let reserved = subject.source.parent_reservation(&builder.state, ctx.daa_score).map_err(refuse)?;
    if reserved.model.map(|(class, _)| class) != Some(subject.class) {
        return Err(refuse("FOW1 Final reservation differs from its registered class"));
    }
    let exposure = u64::try_from(reserved.liability_sompi)
        .ok()
        .filter(|amount| *amount > 0)
        .ok_or_else(|| refuse("FOW1 Final reservation has no representable liability exposure"))?;
    let row = PalwClaimCertificationRowV1 {
        claim: subject.source.claim.as_bytes(),
        class_id: subject.class.as_bytes(),
        producer_bond: palw_kernel_bond_id_v1(producer),
        producer_principal: bond.operator_id.as_bytes(),
        attempt: false,
        final_daa: ctx.daa_score,
        committed_daa: ctx.daa_score,
        committed_span: builder.state.round_seed_anchor.as_ref().map_or(0, |anchor| anchor.span),
        anchor: None,
        draws: Vec::new(),
        drawn_daa: 0,
        deadline_daa: 0,
        attestations: Vec::new(),
        held_reward: exposure,
        payout_payload: bond.payout_payload.as_bytes(),
        outcome: None,
    };
    let class_key = certification_class_key_v1(&row.class_id);
    let mut counters = row_of::<PalwCertificationClassRowV1>(&builder.state, &class_key).unwrap_or_default();
    counters.committed = counters.committed.checked_add(1).ok_or_else(|| refuse("FOW1 class commitment counter exhausted"))?;
    write_row(builder, key, Some(&row))?;
    write_row(builder, class_key, Some(&counters))
}

/// **lane CERT (2026-10-26): a kernel-route claim's `Final` reward is held for SecurityCertified.** Called from the kernel fold's
/// settlement at the producer's escrow `FinalReward` (never a verifier check fee, never the EXEC fee route). Below Gate C (`gate_c_at`
/// the block): `Ok(false)` and the released rule pays at `Final`. Past it: the claim's `'K'` certification row is committed (claim,
/// producer, pool cut at this DAA, exactly as a chain claim's at its `Final`) and the reward, already debited from the poster's
/// escrow, is held in its `'H'` row; `Ok(true)` and nothing is paid now. A second hold of the same claim is refused (the once-only
/// marker before this already stops it; this refusal is the hold's own invariant, not a fallback).
pub(super) fn hold_kernel_final_reward_v1(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    kernel_claim: &[u8; 64],
    producer: &[u8; 64],
    poster: &[u8; 64],
    amount: u64,
) -> Result<bool, PalwStateV2Error> {
    let Some(mirror) = builder.params.rfc0018_v1().copied() else { return Ok(false) };
    if !mirror.gate_c_at(now) {
        return Ok(false);
    }
    let id = palw_kernel_claim_certification_id_v1(kernel_claim);
    let key = certification_kernel_claim_key_v1(&id);
    let hold_key = certification_kernel_hold_key_v1(&id);
    if row_of::<PalwClaimCertificationRowV1>(&builder.state, &key).is_some()
        || row_of::<PalwKernelCertifiedRewardHoldV1>(&builder.state, &hold_key).is_some()
    {
        return Err(refuse("a kernel claim's Final reward is held for certification once"));
    }
    let route = builder.state.kernel_route.as_ref().ok_or_else(|| refuse("kernel certification: no kernel route"))?;
    let producer_key = route.bond_key_of(producer).ok_or_else(|| refuse("kernel certification: the producer has no native bond"))?;
    let poster_key = route.bond_key_of(poster).ok_or_else(|| refuse("kernel certification: the poster has no native bond"))?;
    let class_id = route
        .ledger_checked_v1()
        .map_err(|why| crate::palw_kernel_route_v1::kernel_ledger_projection_state_error_v1(why, refuse))?
        .claims
        .get(kernel_claim)
        .map(|row| row.class_binding_id)
        .ok_or_else(|| refuse("kernel certification: the Final claim is not in the ledger"))?;
    let producer_bond = builder.state.bonds.get(&producer_key).ok_or(PalwStateV2Error::MissingBond(producer_key))?;
    let poster_payload = builder.state.bonds.get(&poster_key).ok_or(PalwStateV2Error::MissingBond(poster_key))?.payout_payload;
    let row = PalwClaimCertificationRowV1 {
        claim: *kernel_claim,
        class_id,
        producer_bond: *producer,
        producer_principal: producer_bond.operator_id.as_bytes(),
        // A kernel claim is user-paid work (no issuance leg); its held reward is the escrow's, kept in the 'H' row.
        attempt: false,
        final_daa: now,
        committed_daa: now,
        committed_span: builder.state.round_seed_anchor.as_ref().map(|anchor| anchor.span).unwrap_or(0),
        anchor: None,
        draws: Vec::new(),
        drawn_daa: 0,
        deadline_daa: 0,
        attestations: Vec::new(),
        held_reward: 0,
        payout_payload: producer_bond.payout_payload.as_bytes(),
        outcome: None,
    };
    let hold = PalwKernelCertifiedRewardHoldV1 {
        version: PALW_KERNEL_CERTIFIED_REWARD_HOLD_VERSION_V1,
        claim: *kernel_claim,
        producer_bond: *producer,
        producer_payload: producer_bond.payout_payload.as_bytes(),
        poster_bond: *poster,
        poster_payload: poster_payload.as_bytes(),
        amount,
        held_daa: now,
    };
    let class_key = certification_class_key_v1(&row.class_id);
    write_row(builder, key, Some(&row))?;
    write_row(builder, hold_key, Some(&hold))?;
    let mut counters = row_of::<PalwCertificationClassRowV1>(&builder.state, &class_key).unwrap_or_default();
    counters.committed = counters.committed.saturating_add(1);
    write_row(builder, class_key, Some(&counters))?;
    Ok(true)
}

/// **lane CERT: the held kernel Final reward settles once, at the certification's decision.** Certifying: paid to the producer exactly
/// as the released `Final` paid it (the bond-budget recipient, the RFC-0016 telemetry, the kernel payout). Any other outcome
/// (`NotCertified`, `Expired`, `NoPopulation`, `Withdrawn`; a conviction after `Final` withdraws): the V3 burn share is burned and the
/// rest is returned to the poster ([`palw_kernel_uncertified_split_v1`], provisional); the
/// producer is never paid uncertified. A producer whose bond left the route before certification is not paid either (returned).
fn settle_kernel_reward_hold_v1(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    kernel_claim: &[u8; 64],
    certified: bool,
) -> Result<(), PalwStateV2Error> {
    let hold_key = certification_kernel_hold_key_v1(&palw_kernel_claim_certification_id_v1(kernel_claim));
    let Some(hold) = row_of::<PalwKernelCertifiedRewardHoldV1>(&builder.state, &hold_key) else {
        return Err(refuse("a decided kernel certification has no held reward"));
    };
    write_row::<PalwKernelCertifiedRewardHoldV1>(builder, hold_key, None)?;
    let producer_key = builder.state.kernel_route.as_ref().and_then(|route| route.bond_key_of(&hold.producer_bond));
    match (certified, producer_key) {
        (true, Some(bond)) => {
            let payload = Hash64::from_bytes(hold.producer_payload);
            builder.consume_kernel_final_reward_v1(kernel_claim, bond, payload, now, hold.amount)?;
            super::palw_rfc0016_fold_v1::rfc0016_note_escrow_payout_v1(builder, now, kernel_claim, hold.amount)?;
            builder.add_kernel_payout(payload, hold.amount)
        }
        // PROVISIONAL (coordinator, 2026-10-26, value delegation): the V3 burn share is never named (burned; the poster's debit
        // stands), the rest returns to the poster. Neither goes to the producer.
        _ => {
            // R-SEAT: the producer's held income row (kept open past Final for this decision) ends unpaid.
            if let Some(bond) = producer_key
                && builder.bond_budget_mirror_at(now).is_some()
            {
                builder.cancel_native_recipient_v1(Hash64::from_bytes(*kernel_claim), bond, 3)?;
            }
            builder.add_kernel_payout(Hash64::from_bytes(hold.poster_payload), palw_kernel_uncertified_split_v1(hold.amount).1)
        }
    }
}

/// The native fold's collection of a decided mining claim retires its `'V'` row (its receipt no longer reads it).
pub(super) fn retire_native_mining_v39(builder: &mut TransitionBuilder<'_>, mining_claim: &Hash64) -> Result<(), PalwStateV2Error> {
    let key = certification_native_key_v39(&palw_native_certification_id_v39(mining_claim));
    if row_of::<PalwClaimCertificationRowV1>(&builder.state, &key).is_some_and(|row| row.outcome.is_some()) {
        write_row::<PalwClaimCertificationRowV1>(builder, key, None)?;
    }
    Ok(())
}

/// **The coinbase site at `Final`**: past the fence the issuance-funded reward leg (the attempt escrow carved from block subsidy)
/// represents consensus credit — it is held in the claim's row and `0` is returned (nothing is named now). Below the fence `escrow`.
pub(super) fn hold_issuance_reward_at_final_v1(
    builder: &mut TransitionBuilder<'_>,
    claim_id: &Hash64,
    claim: &PalwClaimStateV2,
    escrow: u64,
) -> Result<u64, PalwStateV2Error> {
    if policy_governing_claim(builder, claim).is_none() || escrow == 0 {
        return Ok(escrow);
    }
    let key = certification_claim_key_v1(&palw_certification_id_v1(claim_id));
    let mut row: PalwClaimCertificationRowV1 = row_of(&builder.state, &key)
        .ok_or_else(|| refuse("a governed Final has no certification row (commit_at_final_v1 runs first)"))?;
    row.held_reward = row.held_reward.checked_add(escrow).ok_or(PalwStateV2Error::Overflow("held certification reward"))?;
    write_row(builder, key, Some(&row))?;
    Ok(0)
}

/// **Inner 75 naming a certification id** — `None` where the id names no certification row (the attestation is RFC-0017's), else the
/// result of recording one drawn bond's verdict on the claim. A `Reproduced` verdict that names claim index 0 as mismatching is
/// recorded with an all-zero transcript (a negative position).
pub(super) fn try_attest_claim_certification_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    signer: &PalwBondKeyV2,
    attestation: &PalwEligibilityAttestationV1,
) -> Option<Result<(), PalwStateV2Error>> {
    let mirror = builder.params.rfc0018_v1().copied()?;
    if !mirror.gate_c_at(ctx.daa_score) {
        return None;
    }
    let (key, mut row) = [
        certification_claim_key_v1(&attestation.exam),
        certification_kernel_claim_key_v1(&attestation.exam),
        certification_native_key_v39(&attestation.exam),
        certification_fow1_key_v1(&attestation.exam),
    ]
    .into_iter()
    .find_map(|key| row_of::<PalwClaimCertificationRowV1>(&builder.state, &key).map(|row| (key, row)))?;
    Some((|| {
        let now = ctx.daa_score;
        let fow1 = key.first().copied() == Some(CERTIFICATION_FOW1_PREFIX_V1);
        if fow1 && (!builder.extras.private_moe2_registration || !fow1_certification_final_stands_v1(&builder.state, &row, now)) {
            return Err(refuse("FOW1 certification requires a standing successful Final"));
        }
        attestation.validate().map_err(refuse)?;
        if attestation.verifier != palw_kernel_bond_id_v1(signer) {
            return Err(refuse("the attestation's verifier is not its signer"));
        }
        let record = builder.state.bonds.get(signer).ok_or(PalwStateV2Error::MissingBond(*signer))?;
        if !matches!(record.status, PalwBondStatusV2::Active) {
            return Err(refuse("a certification attestation needs an Active bond"));
        }
        if row.outcome.is_some() || row.anchor.is_none() {
            return Err(refuse("the certification is not drawn yet, or already decided"));
        }
        if now > row.deadline_daa {
            return Err(refuse("the certification's attestation deadline has passed"));
        }
        if !row.draws.contains(&attestation.verifier) {
            return Err(refuse("the attesting bond was not drawn for this certification"));
        }
        if row.attestations.iter().any(|a| a.verifier == attestation.verifier) {
            return Err(refuse("the drawn bond already attested this certification"));
        }
        let mismatch = attestation.claim_mismatches.contains(&0);
        if attestation.claim_mismatches.iter().any(|i| *i != 0) {
            return Err(refuse("a certification examines one claim: only index 0 may mismatch"));
        }
        let positive = matches!(attestation.verdict, PalwEligibilityVerdictV1::Reproduced) && !mismatch;
        if positive && attestation.transcript == [0u8; 64] {
            return Err(refuse("a positive certification attestation commits a transcript"));
        }
        // G14 lane closure G-N2: a Reproduced attestor of an owning39 mining claim answers for it — a lock on its free collateral
        // (the seat-lock relation over the claim's reserved exposure and the k-of-m quorum) through the claim's liability; a
        // conviction charges it. An attestor that cannot back it is not counted.
        if positive && key.first().copied() == Some(CERTIFICATION_NATIVE_MINING_PREFIX_V39) {
            native_attestor_lock_v39(builder, ctx, signer, &Hash64::from_bytes(row.claim))?;
        }
        if positive && fow1 {
            if row.held_reward == 0 {
                return Err(refuse("FOW1 certification has no attestor liability exposure"));
            }
            attestor_lock_v1(builder, ctx, signer, &row, Some(Hash64::from_bytes(row.class_id)), row.held_reward)?;
        }
        // lane GC-DUTY (`palw_gate_c_attestor_liability_v1`): a positive attestor of a chain (`'S'`) or kernel (`'K'`) claim answers
        // for it the same way — a lock over the claim's gain; a court conviction of the claim charges it. Negative or withheld
        // attestations lock nothing (withholding is no computation fault).
        if positive && mirror.attestor_liability_at(now) {
            let gain = match key.first().copied() {
                Some(CERTIFICATION_CLAIM_PREFIX_V1) => {
                    let reserved = builder.state.claims.get(&Hash64::from_bytes(row.claim)).map(|c| c.reserved).unwrap_or(0);
                    Some(u64::try_from(reserved).unwrap_or(u64::MAX).max(row.held_reward))
                }
                Some(CERTIFICATION_KERNEL_CLAIM_PREFIX_V1) => Some(
                    row_of::<PalwKernelCertifiedRewardHoldV1>(
                        &builder.state,
                        &certification_kernel_hold_key_v1(&palw_kernel_claim_certification_id_v1(&row.claim)),
                    )
                    .map(|h| h.amount)
                    .unwrap_or(0),
                ),
                _ => None,
            };
            if let Some(gain) = gain {
                let model = (key.first() == Some(&CERTIFICATION_CLAIM_PREFIX_V1)).then(|| Hash64::from_bytes(row.class_id));
                attestor_lock_v1(builder, ctx, signer, &row, model, gain)?;
            }
        }
        row.attestations.push(PalwEligibilityAttestationRowV1 {
            verifier: attestation.verifier,
            verdict: attestation.verdict,
            transcript: if positive { attestation.transcript } else { [0u8; 64] },
            attested_daa: now,
        });
        write_row(builder, key.clone(), Some(&row))?;
        Ok(())
    })())
}

/// **G-N2: the lock a Reproduced attestor of a native mining claim holds** (aux 143, `0x03 ‖ attestor ‖ claim`, counted in the
/// committed ledger with the kernel signer locks).
fn native_attestor_lock_v39(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    signer: &PalwBondKeyV2,
    claim: &Hash64,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_g14_lane_closure_v1::*;
    let mirror = builder.params.rfc0018_v1().copied().ok_or_else(|| refuse("native attestor lock requires RFC-0018"))?;
    let native = super::palw_native_mining_fold_v39::claim(builder.state.kernel_route.as_ref().unwrap(), &claim.as_bytes())?;
    let exposure = native.price.reserved_exposure;
    let amount = palw_kernel_signer_lock_amount_v1(u64::try_from(exposure).unwrap_or(u64::MAX), mirror.certification.k.min(255) as u8);
    let record = builder.state.bonds.get(signer).ok_or(PalwStateV2Error::MissingBond(*signer))?;
    if (record.collateral as u128).saturating_sub(builder.committed_at(signer, ctx.daa_score)?) < amount as u128 {
        return Err(refuse("the attestor cannot back its lock on the native mining claim (G-N2)"));
    }
    let key = palw_native_attestor_lock_key_v1(&palw_kernel_bond_id_v1(signer), &claim.as_bytes());
    let row = PalwKernelSignerLockRowV1 {
        version: PALW_G14_LANE_CLOSURE_ROW_VERSION_V1,
        claim: claim.as_bytes(),
        seat: *signer,
        amount,
        locked_daa: ctx.daa_score,
    };
    super::bmr1::duty_exposure(
        builder,
        super::bmr1::Duty::GateCAttestor,
        *claim,
        Hash64::from_bytes(native.model),
        *signer,
        amount.into(),
        true,
    )?;
    builder.write_kernel_row(PALW_G14_LANE_CLOSURE_TABLE_V1, key, Some(borsh::to_vec(&row).expect("fixed lock row")))?;
    builder.note_kernel_bond(signer)?;
    Ok(())
}
/// **lane GC-DUTY: the lock a positive `'S'` / `'K'` attestor holds** — the G-N2 relation and key (aux 143, `0x03 ‖ attestor ‖
/// claim`, counted in the committed ledger by `signer_locks_of_v1`) over `gain`. An attestor that cannot back it is not counted.
fn attestor_lock_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    signer: &PalwBondKeyV2,
    certification: &PalwClaimCertificationRowV1,
    model: Option<Hash64>,
    gain: u64,
) -> Result<(), PalwStateV2Error> {
    use crate::palw_g14_lane_closure_v1::*;
    let mirror = builder.params.rfc0018_v1().copied().ok_or_else(|| refuse("attestor liability requires RFC-0018"))?;
    let amount = palw_kernel_signer_lock_amount_v1(gain, mirror.certification.k.min(255) as u8);
    if amount == 0 {
        return Ok(());
    }
    let record = builder.state.bonds.get(signer).ok_or(PalwStateV2Error::MissingBond(*signer))?;
    if (record.collateral as u128).saturating_sub(builder.committed_at(signer, ctx.daa_score)?) < amount as u128 {
        return Err(refuse("the attestor cannot back its Gate C liability lock (GC-DUTY)"));
    }
    let claim = &certification.claim;
    if let Some(model) = model {
        super::bmr1::duty_exposure(
            builder,
            super::bmr1::Duty::GateCAttestor,
            Hash64::from_bytes(*claim),
            model,
            *signer,
            amount.into(),
            true,
        )?;
    }
    let key = palw_native_attestor_lock_key_v1(&palw_kernel_bond_id_v1(signer), claim);
    let row = PalwKernelSignerLockRowV1 {
        version: PALW_G14_LANE_CLOSURE_ROW_VERSION_V1,
        claim: *claim,
        seat: *signer,
        amount,
        locked_daa: ctx.daa_score,
    };
    builder.write_kernel_row(PALW_G14_LANE_CLOSURE_TABLE_V1, key, Some(borsh::to_vec(&row).expect("fixed lock row")))?;
    builder.note_kernel_bond(signer)?;
    Ok(())
}

/// lane GC-DUTY: the attestor locks held on the claim of certification row `row_key` (any prefix).
fn attestor_locks_of_row_v1(
    builder: &TransitionBuilder<'_>,
    row_key: &[u8],
) -> Vec<(Vec<u8>, crate::palw_g14_lane_closure_v1::PalwKernelSignerLockRowV1)> {
    use crate::palw_g14_lane_closure_v1::*;
    let Some(route) = builder.state.kernel_route.as_ref() else { return Vec::new() };
    let Some(row) = row_of::<PalwClaimCertificationRowV1>(&builder.state, row_key) else { return Vec::new() };
    row.attestations
        .iter()
        .filter_map(|a| {
            let key = palw_native_attestor_lock_key_v1(&a.verifier, &row.claim);
            let lock: PalwKernelSignerLockRowV1 =
                borsh::from_slice(route.aux.get(&(PALW_G14_LANE_CLOSURE_TABLE_V1, key.clone()))?).ok()?;
            Some((key, lock))
        })
        .collect()
}

fn close_attestor_lot(
    builder: &mut TransitionBuilder<'_>,
    row_key: &[u8],
    lock: &crate::palw_g14_lane_closure_v1::PalwKernelSignerLockRowV1,
) -> Result<Option<crate::palw_bmr1::Source>, PalwStateV2Error> {
    if !builder.extras.private_common_admission || lock.amount == 0 {
        return Ok(None);
    }
    // Kernel certification stores a kernel binding ID in class_id. Only the
    // rows whose class_id denotes the canonical model can own these lots.
    if !matches!(
        row_key.first().copied(),
        Some(CERTIFICATION_CLAIM_PREFIX_V1 | CERTIFICATION_FOW1_PREFIX_V1 | CERTIFICATION_NATIVE_MINING_PREFIX_V39)
    ) {
        return Ok(None);
    }
    if !super::bmr1::bmr1_reservation_required_v1(builder.extras, Some(lock.locked_daa))
        && !super::bmr1::duty_pointer_present(
            &builder.state,
            super::bmr1::Duty::GateCAttestor,
            Hash64::from_bytes(lock.claim),
            lock.seat,
        )
    {
        // The original lock used ordinary exposure, but newer outstanding lots
        // on this bond still limit what Court may collect.
        return Ok(builder.state.bmr1_source(lock.seat));
    }
    let row =
        row_of::<PalwClaimCertificationRowV1>(&builder.state, row_key).ok_or_else(|| refuse("missing Gate C lot certification"))?;
    if row.claim != lock.claim {
        return Err(refuse("Gate C lot belongs to another claim"));
    }
    super::bmr1::duty_exposure(
        builder,
        super::bmr1::Duty::GateCAttestor,
        Hash64::from_bytes(lock.claim),
        Hash64::from_bytes(row.class_id),
        lock.seat,
        lock.amount.into(),
        false,
    )?;
    let source = builder.state.bmr1_source(lock.seat).ok_or_else(|| refuse("missing Gate C funding source"))?;
    Ok(Some(source))
}

fn charge_attestor_lock(
    builder: &mut TransitionBuilder<'_>,
    row_key: &[u8],
    key: Vec<u8>,
    lock: &crate::palw_g14_lane_closure_v1::PalwKernelSignerLockRowV1,
) -> Result<u64, PalwStateV2Error> {
    let source = close_attestor_lot(builder, row_key, lock)?;
    builder.write_kernel_row(crate::palw_g14_lane_closure_v1::PALW_G14_LANE_CLOSURE_TABLE_V1, key, None)?;
    let available = if let Some(source) = source {
        let backing = builder.state.bond(&lock.seat).ok_or(PalwStateV2Error::MissingBond(lock.seat))?;
        if backing.operator_id != source.owner || source.funding != lock.seat {
            return Err(refuse("Gate C lot funding identity changed"));
        }
        // This lock just closed. The source's remaining reservations belong to
        // other duties, even if a prior debit reduced the bond's net collateral.
        backing.collateral.saturating_sub(source.reserved)
    } else {
        builder.state.bond(&lock.seat).map_or(0, |bond| bond.collateral)
    };
    let debit = available.min(lock.amount);
    if debit == 0 {
        return Ok(0);
    }
    builder.slash_bond(lock.seat, u128::from(debit))
}

/// **lane GC-DUTY: a conviction charges every positive attestor's lock** on the claim of `row_key` (burned). Returns the total.
pub(super) fn charge_attestor_locks_of_row_v1(builder: &mut TransitionBuilder<'_>, row_key: &[u8]) -> Result<u64, PalwStateV2Error> {
    let mut total = 0u64;
    for (key, lock) in attestor_locks_of_row_v1(builder, row_key) {
        total = total.saturating_add(charge_attestor_lock(builder, row_key, key, &lock)?);
    }
    Ok(total)
}

/// lane GC-DUTY: the claim of `row_key` left its liability unconvicted — its attestors' locks are released.
pub(super) fn release_attestor_locks_of_row_v1(builder: &mut TransitionBuilder<'_>, row_key: &[u8]) -> Result<(), PalwStateV2Error> {
    for (key, lock) in attestor_locks_of_row_v1(builder, row_key) {
        close_attestor_lot(builder, row_key, &lock)?;
        builder.write_kernel_row(crate::palw_g14_lane_closure_v1::PALW_G14_LANE_CLOSURE_TABLE_V1, key, None)?;
    }
    Ok(())
}

/// **lane GC-DUTY: a convicted `Final` chain claim's positive attestors are charged** (from `reverse_convicted_final`).
pub(super) fn charge_chain_claim_attestors_v1(
    builder: &mut TransitionBuilder<'_>,
    claim_id: &Hash64,
) -> Result<u64, PalwStateV2Error> {
    charge_attestor_locks_of_row_v1(builder, &certification_claim_key_v1(&palw_certification_id_v1(claim_id)))
}

fn native_attestor_locks_v39(
    builder: &TransitionBuilder<'_>,
    claim: &Hash64,
) -> Vec<(Vec<u8>, crate::palw_g14_lane_closure_v1::PalwKernelSignerLockRowV1)> {
    use crate::palw_g14_lane_closure_v1::*;
    let Some(route) = builder.state.kernel_route.as_ref() else { return Vec::new() };
    let Some(row) =
        row_of::<PalwClaimCertificationRowV1>(&builder.state, &certification_native_key_v39(&palw_native_certification_id_v39(claim)))
    else {
        return Vec::new();
    };
    row.attestations
        .iter()
        .filter_map(|a| {
            let key = palw_native_attestor_lock_key_v1(&a.verifier, &claim.as_bytes());
            let lock: PalwKernelSignerLockRowV1 =
                borsh::from_slice(route.aux.get(&(PALW_G14_LANE_CLOSURE_TABLE_V1, key.clone()))?).ok()?;
            Some((key, lock))
        })
        .collect()
}
/// **G-N2: a conviction charges every Reproduced attestor's lock** (what each bond still holds of it; burned). Returns the total.
pub(super) fn charge_native_attestor_locks_v39(builder: &mut TransitionBuilder<'_>, claim: &Hash64) -> Result<u64, PalwStateV2Error> {
    let mut total = 0u64;
    for (key, lock) in native_attestor_locks_v39(builder, claim) {
        total = total.saturating_add(charge_attestor_lock(
            builder,
            &certification_native_key_v39(&palw_native_certification_id_v39(claim)),
            key,
            &lock,
        )?);
    }
    Ok(total)
}
/// G-N2: the claim left its liability uncharged — its attestors' locks are released.
pub(super) fn release_native_attestor_locks_v39(builder: &mut TransitionBuilder<'_>, claim: &Hash64) -> Result<(), PalwStateV2Error> {
    for (key, lock) in native_attestor_locks_v39(builder, claim) {
        close_attestor_lot(builder, &certification_native_key_v39(&palw_native_certification_id_v39(claim)), &lock)?;
        builder.write_kernel_row(crate::palw_g14_lane_closure_v1::PALW_G14_LANE_CLOSURE_TABLE_V1, key, None)?;
    }
    Ok(())
}
/// G-N2: a convicted mining claim's certification is withdrawn — decided or not, it never certifies again.
pub(super) fn withdraw_native_mining_v39(
    builder: &mut TransitionBuilder<'_>,
    claim: &Hash64,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let key = certification_native_key_v39(&palw_native_certification_id_v39(claim));
    if let Some(mut row) = row_of::<PalwClaimCertificationRowV1>(&builder.state, &key) {
        row.outcome = Some((PalwCertificationOutcomeV1::Withdrawn, now));
        write_row(builder, key, Some(&row))?;
    }
    Ok(())
}

/// The global verifier pool at the commit's cut: every Active bond matured before the commit, never the producer's operator. NOT
/// filtered by model possession — the registrant cannot fill it with its own holders.
fn pool_v1(
    state: &PalwChainStateV2,
    policy: &PalwSecurityCertificationPolicyV1,
    row: &PalwClaimCertificationRowV1,
) -> Vec<PalwEligibilityVerifierV1> {
    state
        .bonds
        .iter()
        .filter(|(_, record)| {
            palw_certification_pool_admits_v1(
                policy,
                row.committed_daa,
                &row.producer_principal,
                matches!(record.status, PalwBondStatusV2::Active),
                record.registered_daa,
                record.collateral,
                &record.operator_id.as_bytes(),
            )
        })
        .map(|(key, record)| PalwEligibilityVerifierV1 {
            bond: palw_kernel_bond_id_v1(key),
            operator: record.operator_id.as_bytes(),
            stake: record.collateral,
        })
        .collect()
}

/// **The frontier floor's two writers** (journaled kernel rows): at the first block Gate C is in force, the floor is seeded with the
/// frontier the chain stood at (so activation never moves it back); afterwards a frontier-eligible claim that RETIRES raises it to
/// its own position (a retired claim can no longer be convicted). A no-op below the fence.
pub(super) fn ensure_frontier_floor_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    frontier: (u64, Hash64),
) -> Result<(), PalwStateV2Error> {
    if !builder.params.rfc0018_v1().is_some_and(|mirror| mirror.gate_c_at(ctx.daa_score)) {
        return Ok(());
    }
    if palw_certified_frontier_floor_v1(&builder.state).is_some() {
        return Ok(());
    }
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, ctx)?;
    let floor = PalwCertifiedFrontierFloorV1 { blue_score: frontier.0, block: frontier.1.as_bytes() };
    write_row(builder, certification_frontier_floor_key_v1(), Some(&floor))?;
    Ok(())
}

/// `retire_claim`'s hook: a retiring frontier-eligible `Final` claim raises the floor (it is past every conviction window).
pub(super) fn note_retirement_frontier_floor_v1(
    builder: &mut TransitionBuilder<'_>,
    claim_id: &Hash64,
    claim: &PalwClaimStateV2,
) -> Result<(), PalwStateV2Error> {
    let Some(floor) = palw_certified_frontier_floor_v1(&builder.state) else { return Ok(()) };
    if !matches!(claim.phase, PalwClaimPhaseV2::Final { .. })
        || !crate::palw_rfc0018_v1::palw_gate_c_advances_frontier_v1(builder.params, &builder.state, claim_id, claim)
        || claim.accepted_blue_score <= floor.blue_score
    {
        return Ok(());
    }
    let raised = PalwCertifiedFrontierFloorV1 { blue_score: claim.accepted_blue_score, block: claim.accepted_block.as_bytes() };
    // **RFC-0023 stage 1** (audit F05: the floor update never re-checked the oldest open claim): past the fence the floor rises only
    // through the resolved prefix; a retirement above it is deferred (the highest one kept) and applied when the prefix reaches it.
    if let Some(last) = builder.state.last_point().map(|p| p.daa_score)
        && builder.params.unresolved_bound_active_at(last)
    {
        let through = crate::palw_unresolved_bound_v1::palw_resolved_through_v1(&builder.state, builder.params, last);
        if raised.blue_score > through {
            let key = certification_deferred_floor_key_v1();
            let pending = row_of::<PalwCertifiedFrontierFloorV1>(&builder.state, &key);
            if pending.is_none_or(|p| p.blue_score < raised.blue_score) {
                write_row(builder, key, Some(&raised))?;
            }
            return Ok(());
        }
    }
    write_row(builder, certification_frontier_floor_key_v1(), Some(&raised))?;
    Ok(())
}

/// RFC-0023 stage 1: the key of the deferred floor (`'f'`), the highest retirement not yet inside the resolved prefix.
pub fn certification_deferred_floor_key_v1() -> Vec<u8> {
    vec![b'f']
}

/// RFC-0023 stage 1: apply the deferred floor once the resolved prefix reaches it.
pub(super) fn apply_deferred_frontier_floor_v1(
    builder: &mut TransitionBuilder<'_>,
    resolved_through: u64,
) -> Result<(), PalwStateV2Error> {
    let key = certification_deferred_floor_key_v1();
    let Some(pending) = row_of::<PalwCertifiedFrontierFloorV1>(&builder.state, &key) else { return Ok(()) };
    if pending.blue_score > resolved_through {
        return Ok(());
    }
    if palw_certified_frontier_floor_v1(&builder.state).is_none_or(|f| f.blue_score < pending.blue_score) {
        write_row(builder, certification_frontier_floor_key_v1(), Some(&pending))?;
    }
    write_row::<PalwCertifiedFrontierFloorV1>(builder, key, None)?;
    Ok(())
}

/// **The consensus credit of a claim that just certified** — exactly the expressions the re-derivations read (consistency, retirement,
/// reversal), so the state's accumulators and every re-derivation agree: an attempt's Final safe weight (canonical basis, F-W ceiling,
/// the budget's grant) and one settled anchor; a free-prompt claim's spends so far. Then the held issuance-funded reward is named.
fn credit_certified_v1(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    claim_id: &Hash64,
    claim: &PalwClaimStateV2,
    row: &PalwClaimCertificationRowV1,
) -> Result<(), PalwStateV2Error> {
    let weight = match &claim.source {
        PalwClaimSourceV2::Attempt => {
            let canonical = builder.canonical_claim_weight(claim);
            let contribution =
                palw_claim_safe_contribution_v3(&builder.state.class_shares, claim, builder.uncertified_weightless, canonical);
            let contribution = crate::palw_weight_cap_v1::palw_weight_final_safe_v1(builder.params, claim, contribution);
            builder.state.bond_budget_weight_or(claim_id, contribution)
        }
        PalwClaimSourceV2::FreePrompt { quanta, spent } => {
            let per_quantum = palw_fp_spend_weight_v1(&builder.state, claim, *quanta, &builder.fp_pricing());
            let spent_weight =
                per_quantum.checked_mul(spent.len() as u128).ok_or(PalwStateV2Error::Overflow("certified free-prompt weight"))?;
            builder.state.bond_budget_weight_or(claim_id, spent_weight)
        }
    };
    builder.state.safe_weight = builder.state.safe_weight.checked_add(weight).ok_or(PalwStateV2Error::Overflow("safe_weight"))?;
    if matches!(claim.source, PalwClaimSourceV2::Attempt) {
        builder.settle_anchor(now, true)?;
    }
    // **G-15 (`palw_reward_liability_horizon_v1`)**: past the fence the held reward is NOT named at certification — it waits in the row
    // until the claim's liability horizon (`final + window_court`) has passed and is named by the sweep only if the claim is still
    // certified then (the deferred release in the sweep, which alone names a governed reward and zeroes it, so it is named once even
    // when certification lands past the horizon). The weight credit above is unchanged. Below the fence: named now.
    if crate::palw_g14_gates_v1::palw_certified_reward_held_until_v1(builder.params, claim).is_some()
        || builder.params.claim_local_settlement_active_at(claim.accepted_daa)
    {
        return Ok(());
    }
    name_certified_reward_v1(builder, now, claim_id, claim, row)
}

/// **G-15: a deferred certified reward at its claim's retirement** — the claim's liability window closes at the EARLIER of
/// `final + window_court` (the sweep's release) and its retirement (a retired claim can no longer be convicted). Called by the deadline
/// sweep just before a terminal claim retires: a `Final`, governed, still-certified claim whose held reward has not been named is named
/// here, once (the row's `held_reward` is zeroed). A no-op below the fence, for a voided claim and for a reward already named.
pub(super) fn release_deferred_certified_reward_at_retirement_v1(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    claim_id: &Hash64,
    claim: &PalwClaimStateV2,
) -> Result<(), PalwStateV2Error> {
    if crate::palw_g14_gates_v1::palw_certified_reward_held_until_v1(builder.params, claim).is_none() {
        return Ok(());
    }
    let key = certification_claim_key_v1(&palw_certification_id_v1(claim_id));
    let Some(mut row) = row_of::<PalwClaimCertificationRowV1>(&builder.state, &key) else { return Ok(()) };
    if row.held_reward == 0
        || !row.outcome.is_some_and(|(outcome, _)| outcome.certifies())
        || !crate::palw_rfc0018_v1::palw_independently_work_certified_v1(
            claim_id,
            claim,
            &crate::palw_rfc0018_v1::PalwGateCViewV1::of(builder.params, &builder.state),
        )
    {
        return Ok(());
    }
    name_certified_reward_v1(builder, now, claim_id, claim, &row)?;
    row.held_reward = 0;
    write_row(builder, key, Some(&row))
}

/// RFC23 stage2: the single fenced export of a held certified issuance leg.
/// A dependency denial burns the unissued right, never collateral or a fraud
/// label. A pending dependency preserves both the row and its amount.
pub(super) fn try_release_claim_local_reward_v1(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    id: &Hash64,
    claim: &PalwClaimStateV2,
    retiring: bool,
) -> Result<Option<u64>, PalwStateV2Error> {
    use super::palw_claim_local_rewards_v1::{self as local, RewardReadinessV1};
    if !builder.params.claim_local_settlement_active_at(claim.accepted_daa) {
        return Ok(None);
    }
    let ordinary = if retiring { None } else { local::ordinary_retirement_v1(&builder.state, builder.params, *id, claim, now)? };
    let retire_now = retiring || ordinary.is_some_and(|at| now > at);
    let Some(row) = local::retained_certification_v1(&builder.state, *id)? else {
        if local::hold_hint_v1(&builder.state, *id, claim).is_some() {
            // Preserve the unpaid claim and keep the derived deadline equal to
            // the caller's retry clock even if its certification row is absent.
            local::set_hold_v1(builder, *id, claim, now)?;
            return Ok(Some(now));
        }
        return Ok(None);
    };
    if row.held_reward == 0 || !row.outcome.is_some_and(|(o, _)| o.certifies()) {
        local::clear_hold_v1(builder, now, *id)?;
        if let Some(at) = ordinary {
            builder.disarm_deadline(*id);
            builder.arm_deadline(at, *id)?;
        }
        return Ok(None);
    }
    match local::reward_readiness_v1(&builder.state, builder.params, now, *id, retire_now)? {
        RewardReadinessV1::Hold(at) => {
            let at = at.max(now);
            if retire_now {
                local::set_hold_v1(builder, *id, claim, at)?;
            }
            return Ok(Some(at));
        }
        RewardReadinessV1::Ready => name_certified_reward_v1(builder, now, id, claim, &row)?,
        RewardReadinessV1::Denied => {}
    }
    use crate::palw_native_resource_v1::{NativeCoverageV1, NativeOwnerMutationErrorV1};
    let consumed = row
        .try_mutate_owner_classified_v1(NativeCoverageV1::zero(), |r| {
            r.held_reward = 0;
            Ok::<(), std::convert::Infallible>(())
        })
        .map_err(|e| match e {
            NativeOwnerMutationErrorV1::TypedRam(e) => PalwStateV2Error::NativeResource(e),
            NativeOwnerMutationErrorV1::Rejected(e) => match e {},
            NativeOwnerMutationErrorV1::Bound(e) => PalwStateV2Error::CarriageInconsistent(e),
        })?;
    let mut key = [0u8; 65];
    key[0] = CERTIFICATION_CLAIM_PREFIX_V1;
    key[1..].copy_from_slice(&palw_certification_id_v1(id));
    builder.write_kernel_row_encoded_v1(PALW_SECURITY_CERTIFICATION_TABLE_V1, &key, Some(&*consumed))?;
    local::clear_hold_v1(builder, now, *id)?;
    if let Some(at) = ordinary {
        builder.disarm_deadline(*id);
        builder.arm_deadline(at, *id)?;
    }
    Ok(None)
}

/// **The held issuance reward named** (the certified claim's coinbase leg): once, through the once-only settlement guard.
fn name_certified_reward_v1(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    claim_id: &Hash64,
    claim: &PalwClaimStateV2,
    row: &PalwClaimCertificationRowV1,
) -> Result<(), PalwStateV2Error> {
    // RFC-0008 once-only settlement (dormant): the held issuance reward is named once across every consumer. This guards the
    // PAYMENT only; the weight credit above is Gate C's own (SecurityCertified) and is neither added nor read here.
    let releases = row.held_reward > 0 && {
        use crate::palw_settlement_once_v1::{
            PalwSettlementConsumerV1, PalwSettlementDebitV1, PalwSettlementLegV1, PalwSettlementObligationV1,
        };
        // RFC08-2: the issuance reward drawn at the claim's Final and held for certification — no new R draw; named at once now.
        let final_daa = match claim.phase {
            PalwClaimPhaseV2::Final { final_daa } => Some(final_daa),
            _ => None,
        };
        builder
            .settle_once_liable_v1(
                now,
                PalwSettlementObligationV1::of(PalwSettlementLegV1::CertificationRelease, claim_id.as_bytes()),
                PalwSettlementConsumerV1::SecurityCertification,
                row.held_reward,
                PalwSettlementDebitV1::Held { amount: row.held_reward },
                super::palw_settlement_liability_fold_v1::PalwLegLiabilityV1::V2Claim {
                    claim: *claim_id,
                    final_daa,
                    horizon: None,
                    draw: 0,
                    paid_now: row.held_reward,
                    exported_before: None,
                    vest_until: None,
                },
            )?
            .pays()
    };
    if releases {
        let key = palw_certification_payout_key_v1(claim_id);
        let held = builder.state.pending_payouts.get(&key).map(|p| p.amount).unwrap_or(0);
        let amount = held.checked_add(row.held_reward).ok_or(PalwStateV2Error::Overflow("certified reward"))?;
        builder.write_payout(key, Some(PalwPayoutV2 { payload: Hash64::from_bytes(row.payout_payload), amount }))?;
    }
    Ok(())
}

/// **The sweep** (the kernel route's closing step): draw every committed certification once a later seed anchor exists and the epoch's
/// draw capacity allows; decide every drawn one; credit the certified; retire decided rows whose claim has left the state. A no-op below
/// the fence.
pub(super) fn sweep_security_certification_v1(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
) -> Result<(), PalwStateV2Error> {
    let now = ctx.daa_score;
    let Some(mirror) = builder.params.rfc0018_v1().copied() else { return Ok(()) };
    if !mirror.gate_c_at(now) {
        return Ok(());
    }
    let policy = mirror.certification;
    let Some(route) = builder.state.kernel_route.as_ref() else { return Ok(()) };
    let reserved = route.positive_draw_slots_v2(now, policy.draws_per_epoch);
    let legacy_draw_limit = u64::from(policy.draws_per_epoch).saturating_sub(reserved) as u32;
    let table = PALW_SECURITY_CERTIFICATION_TABLE_V1;
    let rows: Vec<(Vec<u8>, Vec<u8>)> =
        route.aux.range((table, Vec::new())..(table + 1, Vec::new())).map(|((_, key), bytes)| (key.clone(), bytes.clone())).collect();
    let anchor = builder.state.round_seed_anchor;
    let epoch = now / policy.epoch_daa.max(1);
    let mut network = row_of::<PalwCertificationNetworkRowV1>(&builder.state, &certification_network_key_v1()).unwrap_or_default();
    if network.epoch != epoch {
        network = PalwCertificationNetworkRowV1 { epoch, draws: 0 };
    }
    let network_before = network.clone();
    // lane CERT: the kernel ledger, loaded once if an undecided kernel-route row needs its facts.
    let mut kernel_ledger: Option<crate::palw_native_resource_v1::ReservedKernelLedgerV1> = None;
    for (key, bytes) in rows {
        let native = key.first().copied() == Some(CERTIFICATION_NATIVE_MINING_PREFIX_V39);
        let kernel = key.first().copied() == Some(CERTIFICATION_KERNEL_CLAIM_PREFIX_V1);
        let fow1 = key.first().copied() == Some(CERTIFICATION_FOW1_PREFIX_V1) && builder.extras.private_moe2_registration;
        if !(key.first().copied() == Some(CERTIFICATION_CLAIM_PREFIX_V1) || native || kernel || fow1) || key.len() != 65 {
            continue;
        }
        let mut row: PalwClaimCertificationRowV1 = borsh::from_slice(&bytes).map_err(|e| refuse(e.to_string()))?;
        if kernel {
            sweep_kernel_claim_certification_v1(
                builder,
                now,
                &policy,
                anchor.as_ref(),
                &mut network,
                legacy_draw_limit,
                key,
                row,
                &mut kernel_ledger,
            )?;
            continue;
        }
        let claim_id = Hash64::from_bytes(row.claim);
        let claim = if native || fow1 { None } else { builder.state.claims.get(&claim_id).cloned() };
        if fow1 && !fow1_certification_final_stands_v1(&builder.state, &row, now) {
            match builder.state.qf1_court_outcome_at(claim_id, now) {
                Some(Qf1CourtOutcome::Refuted) => {
                    charge_attestor_locks_of_row_v1(builder, &key)?;
                }
                None => release_attestor_locks_of_row_v1(builder, &key)?,
                _ => {}
            }
            if !matches!(row.outcome, Some((PalwCertificationOutcomeV1::Withdrawn, _))) {
                row.outcome = Some((PalwCertificationOutcomeV1::Withdrawn, now));
                write_row(builder, key, Some(&row))?;
            }
            continue;
        }
        // An owning39 mining claim stands while its native claim row and its complete Master escrow Final stand.
        let native_live = native && super::palw_native_mining_fold_v39::native_mining_claim_live_v39(&builder.state, &claim_id);
        if builder.params.claim_local_settlement_active_at(now)
            && let Some(c) = claim.as_ref()
            && builder.params.claim_local_settlement_active_at(c.accepted_daa)
            && (super::palw_claim_local_rewards_v1::hold_hint_v1(&builder.state, claim_id, c).is_some()
                || (row.held_reward > 0 && row.outcome.is_some_and(|(o, _)| o.certifies())))
        {
            // The fenced owner either consumes this amount exactly once or
            // preserves it. Never fall through to the legacy G-15 shortcut.
            try_release_claim_local_reward_v1(builder, now, &claim_id, c, false)?;
            continue;
        }
        // **G-15: a certified reward deferred to the liability horizon** is named here, once, the first sweep strictly past it — and
        // only if the claim still stands certified (a conviction in the window voids it, and the reward is never named: burned).
        if let (Some((outcome, _)), Some(c)) = (row.outcome, claim.as_ref())
            && outcome.certifies()
            && row.held_reward > 0
            && crate::palw_g14_gates_v1::palw_certified_reward_held_until_v1(builder.params, c).is_some_and(|until| now > until)
            && crate::palw_rfc0018_v1::palw_independently_work_certified_v1(
                &claim_id,
                c,
                &crate::palw_rfc0018_v1::PalwGateCViewV1::of(builder.params, &builder.state),
            )
        {
            name_certified_reward_v1(builder, now, &claim_id, c, &row)?;
            row.held_reward = 0;
            write_row(builder, key.clone(), Some(&row))?;
            continue;
        }
        if row.outcome.is_some() {
            // A decided native row is retired by the native fold's own collection (its receipt reads it), never here.
            if claim.is_none() && !native && !fow1 {
                // lane GC-DUTY: the claim is gone unconvicted (a conviction charged the locks already): release them.
                release_attestor_locks_of_row_v1(builder, &key)?;
                write_row::<PalwClaimCertificationRowV1>(builder, key, None)?;
            }
            continue;
        }
        let mut changed = false;
        let draw_charge = if fow1 { u32::from(policy.m) } else { 1 };
        // (Round 5, user decision 2026-10-15: U-2's Probation bar has no subject — model review is abolished — and is removed; every
        // tier's claim is drawn and certified alike.)
        if row.anchor.is_none()
            && (!fow1 || now <= row.committed_daa.saturating_add(policy.certify_by_daa))
            && !palw_certification_public_check_v1(&row.class_id)
            && network.draws.checked_add(draw_charge).is_some_and(|next| next <= legacy_draw_limit)
            && let Some(a) = anchor.as_ref()
            && a.span >= row.committed_span.saturating_add(policy.anchor_delay_spans.max(1))
        {
            let id = if fow1 {
                key[1..].try_into().expect("fixed FOW1 certification key")
            } else if native {
                palw_native_certification_id_v39(&claim_id)
            } else {
                palw_certification_id_v1(&claim_id)
            };
            let execution_key = a.execution_key.as_bytes();
            let seed = palw_certification_seed_v1(&id, a.span, &execution_key);
            row.anchor = Some((a.span, execution_key));
            row.drawn_daa = now;
            row.deadline_daa = now.saturating_add(policy.attest_window_daa);
            network.draws += draw_charge;
            match palw_certification_draw_v1(&seed, &id, &pool_v1(&builder.state, &policy, &row), policy.m) {
                Some(draws) => row.draws = draws,
                None => row.outcome = Some((PalwCertificationOutcomeV1::NoPopulation, now)),
            }
            changed = true;
        }
        if row.outcome.is_none() {
            let facts = if fow1 {
                PalwCertificationClaimFactsV1 { still_final: true, accusation_pending: false }
            } else if native {
                // Native courts settle inside the component jobs before their escrow Final; the Master Final row's presence is
                // the standing fact, and no chain accusation can name a native mining claim.
                // G14 lane closure G-N2: an open post-Final accusation of the mining claim is pending; a convicted claim is not live.
                PalwCertificationClaimFactsV1 {
                    still_final: native_live
                        && !crate::palw_native_receipt_v39::native_mining_convicted_v39(&builder.state, &claim_id),
                    accusation_pending: crate::palw_native_receipt_v39::native_mining_accusation_pending_v39(
                        &builder.state,
                        &claim_id,
                    ),
                }
            } else {
                PalwCertificationClaimFactsV1 {
                    // RFC-0023 stage 1: a governed claim whose `Final` came only after its unresolved bound is withdrawn (no credit).
                    still_final: claim.as_ref().is_some_and(|c| {
                        matches!(c.phase, PalwClaimPhaseV2::Final { .. })
                            && !crate::palw_unresolved_bound_v1::palw_claim_lapsed_bound_v1(builder.params, c, now)
                    }),
                    // G14 R6: an ORIGINAL TIR frame's conviction door is a pending prosecution for Gate C until it closes — the
                    // decision waits (never a deadline failure), so no SecurityCertified credit precedes the last possible verdict.
                    accusation_pending: builder.state.palw_accusation_pending_v1(&claim_id)
                        || builder.state.palw_tir_public_prosecution_open_v1(&claim_id, now),
                }
            };
            if let Some(outcome) = palw_certification_verdict_v1(&policy, &row, facts, now) {
                row.outcome = Some((outcome, now));
                changed = true;
            }
        }
        if let (Some((outcome, _)), true) = (row.outcome, changed) {
            if outcome.certifies() {
                // Write the decided row FIRST: the credit's own reads (`palw_independently_work_certified_v1` in any re-derivation
                // this block runs) then see the claim certified.
                write_row(builder, key.clone(), Some(&row))?;
                // Credit only what the ONE predicate certifies (the U-2 bar, a void, the fence — all inside it), so the credit and every
                // re-derivation read the same answer.
                if let Some(claim) = claim.as_ref()
                    && crate::palw_rfc0018_v1::palw_independently_work_certified_v1(
                        &claim_id,
                        claim,
                        &crate::palw_rfc0018_v1::PalwGateCViewV1::of(builder.params, &builder.state),
                    )
                {
                    credit_certified_v1(builder, now, &claim_id, claim, &row)?;
                }
            }
            let class_key = certification_class_key_v1(&row.class_id);
            let mut counters = row_of::<PalwCertificationClassRowV1>(&builder.state, &class_key).unwrap_or_default();
            if outcome.certifies() {
                counters.certified = counters.certified.saturating_add(1);
            } else {
                // The held issuance-funded reward is never named (burned: never minted), as a voided escrow's.
                counters.failed = counters.failed.saturating_add(1);
            }
            write_row(builder, class_key, Some(&counters))?;
        }
        if changed {
            write_row(builder, key, Some(&row))?;
            if builder.params.claim_local_settlement_active_at(now)
                && row.held_reward > 0
                && row.outcome.is_some_and(|(o, _)| o.certifies())
                && let Some(c) = claim.as_ref()
                && builder.params.claim_local_settlement_active_at(c.accepted_daa)
            {
                try_release_claim_local_reward_v1(builder, now, &claim_id, c, false)?;
            }
        }
    }
    if network != network_before {
        write_row(builder, certification_network_key_v1(), Some(&network))?;
    }
    Ok(())
}

/// **lane CERT: one kernel-route claim's certification in the sweep**: the same anchor rule, epoch capacity, global-pool draw and
/// verdict as a chain claim's (`palw_certification_verdict_v1`). Its facts come from the kernel ledger: `still_final` while the ledger
/// claim is `Final` and unconvicted (a conviction after `Final` withdraws it), `accusation_pending` while any demand on it is open.
/// At the decision the held Final reward settles once (`settle_kernel_reward_hold_v1`). A decided row stays (the claim's public
/// certification status); nothing credits consensus weight here: a kernel claim carries none (`B = F = 0`).
#[allow(clippy::too_many_arguments)]
fn sweep_kernel_claim_certification_v1(
    builder: &mut TransitionBuilder<'_>,
    now: u64,
    policy: &PalwSecurityCertificationPolicyV1,
    anchor: Option<&crate::palw_execution_lane_v1::PalwExecSeedAnchorV1>,
    network: &mut PalwCertificationNetworkRowV1,
    legacy_draw_limit: u32,
    key: Vec<u8>,
    mut row: PalwClaimCertificationRowV1,
    kernel_ledger: &mut Option<crate::palw_native_resource_v1::ReservedKernelLedgerV1>,
) -> Result<(), PalwStateV2Error> {
    // lane GC-DUTY: the positive attestors' locks end exactly when the kernel claim's own liability does (G-K1's fate rule): a
    // conviction charges them; a timeout, a gone row or a passed horizon releases them. The ledger is read only while a lock exists.
    if !attestor_locks_of_row_v1(builder, &key).is_empty() {
        if kernel_ledger.is_none() {
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| refuse("kernel certification: no kernel route"))?;
            *kernel_ledger = Some(
                route
                    .ledger_checked_v1()
                    .map_err(|why| crate::palw_kernel_route_v1::kernel_ledger_projection_state_error_v1(why, refuse))?,
            );
        }
        let ledger = kernel_ledger.as_ref().expect("loaded above");
        use crate::palw_g14_lane_closure_v1::{PalwKernelSignerLockFateV1 as F, palw_kernel_signer_lock_fate_v1};
        match palw_kernel_signer_lock_fate_v1(ledger.claims.get(&row.claim), now) {
            F::Charge => {
                charge_attestor_locks_of_row_v1(builder, &key)?;
            }
            F::Release => release_attestor_locks_of_row_v1(builder, &key)?,
            F::Hold => {}
        }
    }
    if row.outcome.is_some() {
        return Ok(());
    }
    let mut changed = false;
    if row.anchor.is_none()
        && !palw_certification_public_check_v1(&row.class_id)
        && network.draws < legacy_draw_limit
        && let Some(a) = anchor
        && a.span >= row.committed_span.saturating_add(policy.anchor_delay_spans.max(1))
    {
        let id = palw_kernel_claim_certification_id_v1(&row.claim);
        let execution_key = a.execution_key.as_bytes();
        let seed = palw_certification_seed_v1(&id, a.span, &execution_key);
        row.anchor = Some((a.span, execution_key));
        row.drawn_daa = now;
        row.deadline_daa = now.saturating_add(policy.attest_window_daa);
        network.draws = network.draws.saturating_add(1);
        match palw_certification_draw_v1(&seed, &id, &pool_v1(&builder.state, policy, &row), policy.m) {
            Some(draws) => row.draws = draws,
            None => row.outcome = Some((PalwCertificationOutcomeV1::NoPopulation, now)),
        }
        changed = true;
    }
    if row.outcome.is_none() {
        if kernel_ledger.is_none() {
            let route = builder.state.kernel_route.as_ref().ok_or_else(|| refuse("kernel certification: no kernel route"))?;
            *kernel_ledger = Some(
                route
                    .ledger_checked_v1()
                    .map_err(|why| crate::palw_kernel_route_v1::kernel_ledger_projection_state_error_v1(why, refuse))?,
            );
        }
        let ledger = kernel_ledger.as_ref().expect("loaded above");
        let claim_row = ledger.claims.get(&row.claim);
        let facts = PalwCertificationClaimFactsV1 {
            still_final: claim_row
                .is_some_and(|c| !c.convicted && matches!(c.life.state, misaka_palw_kernel::lifecycle::ClaimStateV1::Final { .. })),
            accusation_pending: ledger.demands.keys().any(|(claim, _, _)| *claim == row.claim),
        };
        if let Some(outcome) = palw_certification_verdict_v1(policy, &row, facts, now) {
            row.outcome = Some((outcome, now));
            changed = true;
        }
    }
    if !changed {
        return Ok(());
    }
    write_row(builder, key, Some(&row))?;
    if let Some((outcome, _)) = row.outcome {
        let class_key = certification_class_key_v1(&row.class_id);
        let mut counters = row_of::<PalwCertificationClassRowV1>(&builder.state, &class_key).unwrap_or_default();
        if outcome.certifies() {
            counters.certified = counters.certified.saturating_add(1);
        } else {
            counters.failed = counters.failed.saturating_add(1);
        }
        write_row(builder, class_key, Some(&counters))?;
        settle_kernel_reward_hold_v1(builder, now, &row.claim, outcome.certifies())?;
    }
    Ok(())
}

#[cfg(test)]
mod gc_duty_tests {
    use super::*;
    use std::collections::BTreeSet;

    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn bond(n: u64) -> PalwBondKeyV2 {
        PalwBondKeyV2(crate::tx::TransactionOutpoint { transaction_id: crate::tx::TransactionId::from_u64_word(n), index: 0 })
    }
    fn state() -> PalwChainStateV2 {
        let mut state = PalwChainStateV2::genesis();
        for n in 1..=4u64 {
            state.bonds.insert(
                bond(n),
                PalwBondStateV2 {
                    pubkey: vec![n as u8],
                    operator_id: h(n as u8),
                    collateral: 10_000,
                    slashed: 0,
                    status: PalwBondStatusV2::Active,
                    registered_daa: 0,
                    payout_payload: h(n as u8 + 100),
                    capable_classes: BTreeSet::new(),
                },
            );
        }
        state
    }
    fn extras() -> PalwTransitionExtrasV1 {
        PalwTransitionExtrasV1 {
            kernel_route: Some(crate::palw_kernel_route_v1::PalwKernelRouteExtrasV1 {
                network_domain: h(1),
                ruleset_digest: h(2),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// An `'S'` row with Reproduced attestors 3 and 4 (each locked 600) and a negative attestor 2 (no lock).
    fn world(tb: &mut TransitionBuilder<'_>, claim: &Hash64) -> Vec<u8> {
        use crate::palw_g14_lane_closure_v1::*;
        let at = PalwBlockContextV2 { block: h(200), daa_score: 1, blue_score: 1, subsidy: 0 };
        super::super::palw_kernel_route_fold_v1::ensure_route_header(tb, &at).unwrap();
        let attest = |n: u64, verdict| PalwEligibilityAttestationRowV1 {
            verifier: palw_kernel_bond_id_v1(&bond(n)),
            verdict,
            transcript: if matches!(verdict, PalwEligibilityVerdictV1::Reproduced) { [n as u8; 64] } else { [0; 64] },
            attested_daa: 15,
        };
        let row = PalwClaimCertificationRowV1 {
            claim: claim.as_bytes(),
            class_id: [8; 64],
            producer_bond: palw_kernel_bond_id_v1(&bond(1)),
            producer_principal: h(1).as_bytes(),
            attempt: true,
            final_daa: 5,
            committed_daa: 5,
            committed_span: 0,
            anchor: Some((1, [0; 64])),
            draws: [2u64, 3, 4].iter().map(|n| palw_kernel_bond_id_v1(&bond(*n))).collect(),
            drawn_daa: 12,
            deadline_daa: 30,
            attestations: vec![
                attest(2, PalwEligibilityVerdictV1::Unavailable),
                attest(3, PalwEligibilityVerdictV1::Reproduced),
                attest(4, PalwEligibilityVerdictV1::Reproduced),
            ],
            held_reward: 0,
            payout_payload: [0; 64],
            outcome: Some((PalwCertificationOutcomeV1::Certified, 18)),
        };
        let key = certification_claim_key_v1(&palw_certification_id_v1(claim));
        write_row(tb, key.clone(), Some(&row)).unwrap();
        for n in [3u64, 4] {
            let lock = PalwKernelSignerLockRowV1 { version: 1, claim: claim.as_bytes(), seat: bond(n), amount: 600, locked_daa: 15 };
            tb.write_kernel_row(
                PALW_G14_LANE_CLOSURE_TABLE_V1,
                palw_native_attestor_lock_key_v1(&palw_kernel_bond_id_v1(&bond(n)), &claim.as_bytes()),
                Some(borsh::to_vec(&lock).unwrap()),
            )
            .unwrap();
        }
        key
    }

    #[test]
    fn gc_duty_a_conviction_slashes_only_the_positive_attestors_and_a_retirement_releases() {
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let (state, extras) = (state(), extras());
        let claim = h(77);

        let mut tb = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        world(&mut tb, &claim);
        assert_eq!(tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(3)), 600, "in the committed ledger");
        assert_eq!(charge_chain_claim_attestors_v1(&mut tb, &claim).unwrap(), 1_200);
        assert_eq!(
            [2u64, 3, 4].map(|n| tb.state.bonds[&bond(n)].collateral),
            [10_000, 9_400, 9_400],
            "the withholder/negative is untouched"
        );
        assert_eq!(tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(3)), 0);
        assert_eq!(charge_chain_claim_attestors_v1(&mut tb, &claim).unwrap(), 0, "once");

        let mut tb = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let key = world(&mut tb, &claim);
        release_attestor_locks_of_row_v1(&mut tb, &key).unwrap();
        assert_eq!([3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral), [10_000, 10_000]);
        assert_eq!(tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(4)), 0, "released");
    }

    #[test]
    fn rfc40_prefix_export_final_reversal_preserves_attestors_while_computation_fraud_charges_them() {
        use crate::palw_rfc0018_v1::{PalwRfc0018MirrorV1, palw_gate_c_governs_v1, palw_gate_c_weight_v1};
        // This dispatch fixture seeds an already decided certification and real
        // rooted locks. It does not claim to exercise the signed draw lifecycle.
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap().with_rfc0018_v1(Some(
            PalwRfc0018MirrorV1 { gate_c_from_daa: Some(0), attestor_liability_from_daa: Some(0), ..Default::default() },
        ));
        let unrelated_weight = 7;
        let (state, extras) = (state(), extras());
        let claim_id = h(77);
        for (reason, balance, lock) in [(PalwVoidReasonV2::PrefixExportFraud, 10_000, 600), (PalwVoidReasonV2::CourtFraud, 9_400, 0)] {
            let mut tb = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
            let key = world(&mut tb, &claim_id);
            let mut certification: PalwClaimCertificationRowV1 = row_of(&tb.state, &key).unwrap();
            certification.attempt = false;
            write_row(&mut tb, key.clone(), Some(&certification)).unwrap();
            let claim = PalwClaimStateV2 {
                source: PalwClaimSourceV2::FreePrompt { quanta: 1, spent: [0].into_iter().collect() },
                class_id: h(8),
                bond: bond(1),
                pwu: 10,
                accepted_daa: 5,
                rebound_daa: None,
                accepted_blue_score: 5,
                accepted_block: h(205),
                trace_root: h(31),
                output_root: h(32),
                execution_root: h(41),
                trace_chunk_count: 1,
                trace_retention_daa: 100,
                reserved: 10,
                immature_contribution: 0,
                escrowed_reward: 0,
                work_leaves: 10,
                work_id: None,
                phase: PalwClaimPhaseV2::Final { final_daa: 5 },
                rights_reserved: 0,
                job_identity: h(42),
                rcore: PalwClaimRcoreV1::default(),
            };
            assert!(palw_gate_c_governs_v1(&params, &claim));
            let ungated = palw_fp_spend_weight_v1(&tb.state, &claim, 1, &tb.fp_pricing());
            assert_eq!(ungated, 10);
            let mut undecided = certification.clone();
            undecided.outcome = None;
            write_row(&mut tb, key.clone(), Some(&undecided)).unwrap();
            assert_eq!(
                palw_gate_c_weight_v1(&params, &tb.state, &claim_id, &claim, ungated),
                0,
                "Final alone contributes no credit under this active Gate C fixture"
            );
            write_row(&mut tb, key, Some(&certification)).unwrap();
            let credited = palw_gate_c_weight_v1(&params, &tb.state, &claim_id, &claim, ungated);
            assert_eq!(credited, 10, "the retained decided row actually passes the production Gate C predicate");
            tb.state.claims.insert(claim_id, claim);
            tb.state.safe_weight = unrelated_weight + credited;
            let at = PalwBlockContextV2 { block: h(220), daa_score: 20, blue_score: 20, subsidy: 0 };
            // Exercise the actual Final reversal, including its signer-liability
            // dispatch. An export promise was signed by the producer alone.
            tb.reverse_convicted_final(&at, claim_id, reason).unwrap();
            assert_eq!(tb.state.safe_weight, unrelated_weight, "remove exactly this source credit, preserving unrelated Final weight");
            assert!(matches!(tb.state.claims[&claim_id].phase,
                PalwClaimPhaseV2::Voided { reason: recorded, .. } if recorded == reason));
            assert_eq!([3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral), [balance, balance]);
            assert_eq!([3u64, 4].map(|n| tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(n))), [lock, lock]);
            assert_eq!(tb.state.bonds[&bond(2)].collateral, 10_000, "negative verifier has no positive approval liability");
            assert_eq!(
                palw_gate_c_weight_v1(&params, &tb.state, &claim_id, &tb.state.claims[&claim_id], ungated),
                0,
                "a preserved certification row cannot restore a voided source's credit"
            );
            let after_void = PalwBlockContextV2 { block: h(221), daa_score: 21, blue_score: 21, subsidy: 0 };
            sweep_security_certification_v1(&mut tb, &after_void).unwrap();
            assert_eq!(
                [3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral),
                [balance, balance],
                "the later certification sweep must not turn export fraud into old-attestor blame"
            );
            assert_eq!([3u64, 4].map(|n| tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(n))), [lock, lock]);
            assert_eq!(tb.state.safe_weight, unrelated_weight);
            // Reversing an already voided row does not create a second debit.
            tb.reverse_convicted_final(&at, claim_id, reason).unwrap();
            assert_eq!([3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral), [balance, balance]);
            assert_eq!(tb.state.safe_weight, unrelated_weight);
        }
    }

    #[test]
    fn rfc40_prefix_export_void_does_not_hide_later_computation_attestor_liability() {
        use crate::palw_rfc0018_v1::{PalwRfc0018MirrorV1, palw_gate_c_weight_v1};
        // This is the already-authenticated conviction dispatch boundary. The
        // manually seeded decided row/locks do not claim an ML-DSA draw or
        // execution-evidence authentication lifecycle; those are separate tests.
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap().with_rfc0018_v1(Some(
            PalwRfc0018MirrorV1 { gate_c_from_daa: Some(0), attestor_liability_from_daa: Some(0), ..Default::default() },
        ));
        let (state, extras) = (state(), extras());
        let mut tb = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let claim_id = h(77);
        let key = world(&mut tb, &claim_id);
        let mut certification: PalwClaimCertificationRowV1 = row_of(&tb.state, &key).unwrap();
        certification.attempt = false;
        write_row(&mut tb, key, Some(&certification)).unwrap();
        let claim = PalwClaimStateV2 {
            source: PalwClaimSourceV2::FreePrompt { quanta: 1, spent: [0].into_iter().collect() },
            class_id: h(8),
            bond: bond(1),
            pwu: 10,
            accepted_daa: 5,
            rebound_daa: None,
            accepted_blue_score: 5,
            accepted_block: h(205),
            trace_root: h(31),
            output_root: h(32),
            execution_root: h(41),
            trace_chunk_count: 1,
            trace_retention_daa: 100,
            reserved: 10,
            immature_contribution: 0,
            escrowed_reward: 0,
            work_leaves: 10,
            work_id: None,
            phase: PalwClaimPhaseV2::Final { final_daa: 5 },
            rights_reserved: 0,
            job_identity: h(42),
            rcore: PalwClaimRcoreV1::default(),
        };
        let weight = palw_gate_c_weight_v1(
            &params,
            &tb.state,
            &claim_id,
            &claim,
            palw_fp_spend_weight_v1(&tb.state, &claim, 1, &tb.fp_pricing()),
        );
        assert_eq!(weight, 10);
        tb.state.claims.insert(claim_id, claim);
        let unrelated_weight = 7;
        tb.state.safe_weight = unrelated_weight + weight;
        let at = PalwBlockContextV2 { block: h(220), daa_score: 20, blue_score: 20, subsidy: 0 };
        tb.act_on_convicted_claim_as_v1(&at, claim_id, None, PalwVoidReasonV2::PrefixExportFraud).unwrap();
        assert_eq!(tb.state.safe_weight, unrelated_weight);
        assert_eq!([3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral), [10_000, 10_000]);
        assert_eq!([3u64, 4].map(|n| tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(n))), [600, 600]);
        // Repeated export-only dispatch cannot acquire base-execution blame.
        tb.act_on_convicted_claim_as_v1(&at, claim_id, None, PalwVoidReasonV2::PrefixExportFraud).unwrap();
        assert_eq!([3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral), [10_000, 10_000]);
        let later = PalwBlockContextV2 { block: h(221), daa_score: 21, blue_score: 21, subsidy: 0 };
        tb.act_on_convicted_claim_v1(&later, claim_id, None).unwrap();
        assert_eq!([3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral), [9_400, 9_400]);
        assert_eq!([3u64, 4].map(|n| tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(n))), [0, 0]);
        assert_eq!(tb.state.safe_weight, unrelated_weight, "the source's weight was already removed once");
        assert!(
            matches!(tb.state.claims[&claim_id].phase, PalwClaimPhaseV2::Voided { reason: PalwVoidReasonV2::PrefixExportFraud, .. }),
            "the original void reason is not rewritten to manufacture old signer blame"
        );
        // The actual lock deletion is the once marker even though the retained
        // claim still records its first export void reason.
        tb.act_on_convicted_claim_v1(&later, claim_id, None).unwrap();
        tb.act_on_convicted_claim_as_v1(&later, claim_id, None, PalwVoidReasonV2::PrefixExportFraud).unwrap();
        sweep_security_certification_v1(&mut tb, &later).unwrap();
        assert_eq!([3u64, 4].map(|n| tb.state.bonds[&bond(n)].collateral), [9_400, 9_400]);
        assert_eq!(tb.state.bonds[&bond(2)].collateral, 10_000);
        assert_eq!(
            tb.state.bonds[&bond(1)].collateral,
            10_000,
            "the producer AG2 tier is a separate upstream conviction leg, not invented by this dispatcher"
        );
        assert_eq!(tb.state.safe_weight, unrelated_weight);
    }

    #[test]
    fn gc_duty_the_node_read_names_drawn_unattested_open_rows_only_past_gate_c() {
        use crate::palw_rfc0018_v1::PalwRfc0018MirrorV1;
        let base = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let (state, extras) = (state(), extras());
        let claim = h(77);
        let mut tb = TransitionBuilder::new(&state, &base, false, false, false, false, &extras);
        let key = world(&mut tb, &claim);
        let mut row: PalwClaimCertificationRowV1 = row_of(&tb.state, &key).unwrap();
        row.outcome = None;
        row.attestations.retain(|a| a.verifier != palw_kernel_bond_id_v1(&bond(4)));
        write_row(&mut tb, key, Some(&row)).unwrap();
        let s = tb.state.clone();
        let armed = base.clone().with_rfc0018_v1(Some(PalwRfc0018MirrorV1 { gate_c_from_daa: Some(10), ..Default::default() }));
        assert!(palw_certification_duties_v1(&s, &base, &bond(4), 20).is_empty(), "no Gate C, no duty");
        assert!(palw_certification_duties_v1(&s, &armed, &bond(4), 9).is_empty(), "below the fence");
        let owed = palw_certification_duties_v1(&s, &armed, &bond(4), 20);
        assert_eq!(owed.len(), 1);
        assert_eq!((owed[0].claim_id, owed[0].positions, owed[0].native, owed[0].deadline_daa), (claim, 1, false, 30));
        assert!(palw_certification_duties_v1(&s, &armed, &bond(3), 20).is_empty(), "already attested");
        assert!(palw_certification_duties_v1(&s, &armed, &bond(1), 20).is_empty(), "not drawn");
        assert!(palw_certification_duties_v1(&s, &armed, &bond(4), 30).is_empty(), "the deadline passed");
    }

    #[test]
    fn fow1_panel_payees_follow_the_signed_close_and_approved_draw() {
        use crate::palw_tb1::{
            panel_payee,
            panel_reply_carrier::{PanelReplayDuty, actor_id},
        };
        use libcrux_ml_dsa::ml_dsa_87;
        let mut state = state();
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = extras();
        let chain = [5; 64];
        let freeze = [6; 64];
        let claim = h(80);
        let mut carriers = Vec::new();
        let mut selected = Vec::new();
        for n in [2, 3] {
            let actor_key = ml_dsa_87::generate_key_pair([n; 32]);
            let bond_key = ml_dsa_87::generate_key_pair([n + 10; 32]);
            let actor = actor_id(&actor_key.verification_key);
            let bond = bond(u64::from(n));
            let record = state.bonds.get_mut(&bond).unwrap();
            record.pubkey = bond_key.verification_key.as_slice().to_vec();
            let msg = panel_payee::message(&chain, &freeze, actor, bond, record.payout_payload);
            let consent = ml_dsa_87::sign(&actor_key.signing_key, &msg, panel_payee::DOMAIN, [n; 32]).unwrap();
            let counter = ml_dsa_87::sign(&bond_key.signing_key, &msg, panel_payee::DOMAIN, [n; 32]).unwrap();
            let bytes = panel_payee::payload(&actor_key.verification_key, bond, record.payout_payload, &consent, &counter);
            carriers.push(crate::tx::Transaction::new(0, vec![], vec![], 0, crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE, 0, bytes));
            selected.push(actor);
        }
        use crate::{block::Block, header::Header, palw_native_resource_v1::NativeDecodeErrorV1};
        let mut header = Header::from(&crate::config::genesis::PALW_T12_GENESIS);
        header.daa_score = 5;
        header.hash_merkle_root = crate::merkle::calc_hash_merkle_root(carriers.iter());
        header.finalize();
        let close = Block::new(header.clone(), carriers.clone());
        let rows = panel_payee::read_committed_close(&state, &chain, close.hash(), &freeze, &close).unwrap();
        let substituted = Block::new(header, vec![carriers[0].clone()]);
        assert!(matches!(
            panel_payee::read_committed_close(&state, &chain, close.hash(), &freeze, &substituted),
            Err(NativeDecodeErrorV1::Decode(panel_payee::PayeeError::History))
        ));
        state.bonds.get_mut(&bond(2)).unwrap().registered_daa = 6;
        assert!(panel_payee::read_committed_close(&state, &chain, close.hash(), &freeze, &close).is_err());
        state.bonds.get_mut(&bond(2)).unwrap().registered_daa = 0;
        assert!(panel_payee::read_close(&state, &chain, &[7; 64], 5, &carriers).is_err());
        for offset in [0, 4627] {
            let mut altered = carriers.clone();
            let last = altered[0].payload.len() - 1 - offset;
            altered[0].payload[last] ^= 1;
            assert!(panel_payee::read_close(&state, &chain, &freeze, 5, &altered).is_err());
        }
        carriers.push(carriers[0].clone());
        assert!(panel_payee::read_close(&state, &chain, &freeze, 5, &carriers).is_err());
        let mut tb = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let point = PalwBlockContextV2 { block: h(10), blue_score: 1, daa_score: 1, subsidy: 0 };
        super::super::palw_kernel_route_fold_v1::ensure_route_header(&mut tb, &point).unwrap();
        let table = super::super::qf1_terminal_court::TABLE;
        let key = |tag| [vec![tag], claim.as_bytes().to_vec()].concat();
        selected.reverse();
        let duty = PanelReplayDuty {
            chain,
            original: claim,
            original_block: h(81),
            certificate: h(82),
            deadline: 12,
            duty: [8; 64],
            selected,
        };
        tb.write_kernel_row(table, key(b'R'), Some(borsh::to_vec(&(duty.original_block, duty.deadline)).unwrap())).unwrap();
        tb.write_kernel_row(table, key(b'D'), Some(borsh::to_vec(&duty).unwrap())).unwrap();
        let seats = |state: &PalwChainStateV2, miner, rows: &[panel_payee::Payee]| {
            panel_payee::selected_bonds(state, &chain, claim, miner, rows)
        };
        assert!(seats(&tb.state, Some(bond(1)), &rows).is_err());
        tb.write_kernel_row(table, key(b'A'), Some(borsh::to_vec(&h(83)).unwrap())).unwrap();
        let payees = seats(&tb.state, Some(bond(1)), &rows).unwrap();
        assert_eq!(panel_payee::payments(payees.clone(), 100).unwrap(), [(bond(3), 50), (bond(2), 50)]);
        assert!(panel_payee::payments(payees.clone(), 99).is_err());
        assert!(panel_payee::payments(payees, 0).unwrap().is_empty());
        assert_eq!(seats(&tb.state, Some(bond(1)), &rows).unwrap(), [bond(3), bond(2)]);
        assert!(seats(&tb.state, Some(bond(2)), &rows).is_err());
        assert!(seats(&tb.state, Some(bond(1)), &rows[..1]).is_err());
        tb.state.bonds.get_mut(&bond(2)).unwrap().payout_payload = h(99);
        assert!(seats(&tb.state, Some(bond(1)), &rows).is_err());
    }

    #[test]
    fn fow1_court_closes_on_the_first_crossing_of_the_retained_original_deadline() {
        use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
        let state = state();
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = extras();
        let mut tb = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let parent = PalwBlockContextV2 { block: h(10), daa_score: 11, blue_score: 11, subsidy: 0 };
        super::super::palw_kernel_route_fold_v1::ensure_route_header(&mut tb, &parent).unwrap();
        tb.state.last_point = Some(parent);
        let source = Moe2AwardReference { claim: h(80), attempt: [9; 32], close: h(90), slot: 3, reservation: h(91) };
        let subject =
            Fow1CertificationSubjectV1::from_qf1(&h(1).as_bytes(), h(82), 10, source, &h(92).as_bytes(), h(101), h(8), h(93), 12);
        let table = super::super::qf1_terminal_court::TABLE;
        let key = |tag| [vec![tag], source.claim.as_bytes().to_vec()].concat();
        tb.write_kernel_row(table, key(b'A'), Some(borsh::to_vec(&h(83)).unwrap())).unwrap();
        for (block, deadline, expected) in [(h(81), 12u64, false), (h(82), 11, false), (h(82), 12, true)] {
            tb.write_kernel_row(table, key(b'R'), Some(borsh::to_vec(&(block, deadline)).unwrap())).unwrap();
            assert_eq!(subject.closes_replayed_original(&tb.state, parent.block, 12), expected);
        }
        assert!(!subject.closes_replayed_original(&tb.state, parent.block, 11));
        assert!(subject.closes_replayed_original(&tb.state, parent.block, 15));
        assert!(!subject.closes_replayed_original(&tb.state, h(99), 15));
        tb.state.last_point = Some(PalwBlockContextV2 { daa_score: 12, ..parent });
        assert!(!subject.closes_replayed_original(&tb.state, parent.block, 15));
    }

    #[test]
    fn fow1_committed_final_uses_independent_draw_votes_and_existing_prosecution_clock() {
        fow1_draw_and_prosecution(false);
    }

    #[test]
    fn bmr1_fow1_gate_c_lots_follow_the_original_draw_and_prosecution() {
        fow1_draw_and_prosecution(true);
    }

    fn fow1_draw_and_prosecution(common: bool) {
        use crate::{palw_execution_lane_v1::PalwExecSeedAnchorV1, palw_rfc0018_v1::PalwRfc0018MirrorV1};

        let policy = PalwSecurityCertificationPolicyV1 {
            m: 3,
            k: 2,
            anchor_delay_spans: 1,
            attest_window_daa: 4,
            prosecution_window_daa: 9,
            certify_by_daa: 8,
            verifier_maturity_daa: 1,
            verifier_min_collateral_sompi: 1,
            draws_per_epoch: 20,
            epoch_daa: 100,
            ..Default::default()
        };
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0)
            .unwrap()
            .with_rfc0018_v1(Some(PalwRfc0018MirrorV1 { gate_c_from_daa: Some(1), certification: policy, ..Default::default() }));
        use crate::palw_tb1::exec_registration::{PRODUCER_CONSENT_DOMAIN, bonded_beneficiary, producer_consent_message};
        use libcrux_ml_dsa::ml_dsa_87;
        let producer_key = ml_dsa_87::generate_key_pair([31; 32]);
        let mut state = state();
        state.bonds.get_mut(&bond(1)).unwrap().pubkey = producer_key.verification_key.as_ref().to_vec();
        let extras = PalwTransitionExtrasV1 { private_moe2_registration: true, private_common_admission: common, ..extras() };
        let mut tb = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let at = |daa| PalwBlockContextV2 { block: Hash64::from_u64_word(400 + daa), daa_score: daa, blue_score: daa, subsidy: 0 };
        super::super::palw_kernel_route_fold_v1::ensure_route_header(&mut tb, &at(1)).unwrap();

        use super::super::qf1_terminal_court::{Fow1SuccessfulFinalV1, fold_terminal_court};
        use crate::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
        let claim = h(80);
        let final_daa = 12u64;
        let subject = Fow1CertificationSubjectV1::from_qf1(
            &h(1).as_bytes(),
            h(82),
            10,
            Moe2AwardReference { claim, attempt: [9; 32], close: h(90), slot: 3, reservation: h(91) },
            &h(92).as_bytes(),
            bonded_beneficiary(&bond(1), h(101)),
            h(8),
            h(93),
            final_daa,
        );
        let subject_id = *subject.id();
        let key = certification_fow1_key_v1(&subject_id);
        let court_table = super::super::qf1_terminal_court::TABLE;
        let court_key = |tag| [vec![tag], claim.as_bytes().to_vec()].concat();
        {
            let without_work = |parent: &PalwChainStateV2, current: &PalwChainStateV2| {
                super::super::private_moe2_settlement::check_award_court(parent, current, &params, 21, claim, None, bond(1))
            };
            assert!(matches!(without_work(&tb.state, &tb.state), Ok(None)));
            let mut broken = tb.state.clone();
            broken.kernel_route.as_mut().unwrap().aux.insert((court_table, court_key(b'R')), vec![1]);
            assert!(broken.qf1_original_receipt(claim).is_none());
            assert!(without_work(&tb.state, &broken).is_err(), "an unreadable QF1 receipt must not select legacy settlement");
            assert!(without_work(&broken, &tb.state).is_err(), "removing the receipt cannot enable payment in the same block");
        }
        tb.write_kernel_row(court_table, court_key(b'R'), Some(borsh::to_vec(&(h(82), final_daa)).unwrap())).unwrap();
        tb.state.last_point = Some(at(11));
        tb.state.round_seed_anchor = Some(PalwExecSeedAnchorV1 { span: 2, block: h(84), execution_key: h(85) });
        // The fixture supplies the successful mining Final handoff. The
        // normal evaluation-only QF1 intake cannot create it.
        let sign = |slot| {
            std::sync::Arc::new(
                ml_dsa_87::sign(
                    &producer_key.signing_key,
                    &producer_consent_message(&h(1).as_bytes(), &h(92).as_bytes(), slot),
                    PRODUCER_CONSENT_DOMAIN,
                    [42; 32],
                )
                .unwrap(),
            )
        };
        let carrier = |n, slot| {
            crate::tx::Transaction::new(
                0,
                vec![],
                vec![],
                0,
                crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                crate::palw_tb1::exec_registration::producer_consent_payload(&bond(n), &sign(slot)),
            )
        };
        let tx = carrier(1, 3);
        let missing = subject.with_original_producer(&tb.state, &[]).unwrap();
        assert!(missing.producer().is_none());
        let mut truncated = tx.clone();
        truncated.payload.pop();
        for bad in [vec![carrier(4, 3)], vec![carrier(1, 4)], vec![tx.clone(), tx.clone()], vec![truncated]] {
            assert!(subject.with_original_producer(&tb.state, &bad).is_err());
        }
        let subject = subject.with_original_producer(&tb.state, &[tx]).unwrap();
        assert_eq!(subject.producer(), Some(bond(1)));
        let finality = Fow1SuccessfulFinalV1 { parent: at(11).block, point: at(final_daa), subject };
        let close_final = |tb: &mut TransitionBuilder<'_>| {
            fold_terminal_court(tb, Some(at(11).block), &at(final_daa), Qf1TerminalUpdate::SuccessFinal(finality.clone()))
        };
        let before = tb.state.state_root();
        assert!(close_final(&mut tb).is_err(), "a receipt without PANEL approval cannot finalize");
        assert_eq!(tb.state.state_root(), before);
        tb.write_kernel_row(court_table, court_key(b'A'), Some(borsh::to_vec(&h(83)).unwrap())).unwrap();
        let approved = tb.state.state_root();
        assert!(close_final(&mut tb).is_err(), "the certified Original alone supplies no liability");
        assert_eq!(tb.state.state_root(), approved);
        use crate::palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwBudgetOriginV1, PalwBudgetVectorV1};
        let policy_budget = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let reserve = |class, expires_at| {
            let mut budget = PalwBondBudgetStateV1::new(0, &policy_budget);
            budget
                .reserve_liable(
                    &policy_budget,
                    10_000,
                    subject.source.reservation,
                    bond(4),
                    Some((class, 0)),
                    3,
                    PalwBudgetVectorV1 { claims: 1, reward_sompi: 1000, ..Default::default() },
                    1200,
                    PalwBudgetOriginV1::Moe2ExecBound { expires_at, close: subject.source.close, slot: subject.source.slot },
                    true,
                    &mut Vec::new(),
                )
                .unwrap();
            budget
        };
        for (class, expiry) in [(h(9), 30), (subject.class, final_daa)] {
            tb.state.bond_budget = Some(reserve(class, expiry));
            let before = tb.state.state_root();
            assert!(close_final(&mut tb).is_err());
            assert_eq!(tb.state.state_root(), before);
        }
        tb.state.bond_budget = Some(reserve(subject.class, 30));
        if common {
            let stop_key = super::super::qf1_terminal_court::key(b's', &subject.class.as_bytes());
            let stop = borsh::to_vec(&(h(96), 1u64, 1u64)).unwrap();
            tb.write_kernel_row(court_table, stop_key.clone(), Some(stop)).unwrap();
            let held = tb.state.state_root();
            assert!(close_final(&mut tb).is_err(), "a model stop in the current fold takes precedence over Final");
            assert_eq!(tb.state.state_root(), held);
            tb.write_kernel_row(court_table, stop_key, None).unwrap();
        }
        let mut outstanding = tb.state.bond_budget().unwrap().clone();
        let read = |close, slot, reservation| {
            assert_eq!((close, slot, reservation), (subject.source.close, subject.source.slot, subject.source.reservation));
            Ok(5)
        };
        assert_eq!(outstanding.exec_reservation_pruning_ceiling(read), Ok(Some(4)));
        assert!(outstanding.exec_reservation_pruning_ceiling(|_, _, _| Err("unavailable")).is_err());
        let mut mixed = outstanding.clone();
        for (n, origin) in [
            (5, PalwBudgetOriginV1::Moe2ExecBound { expires_at: 31, close: subject.source.close, slot: 4 }),
            (6, PalwBudgetOriginV1::Moe2ExecBound { expires_at: 32, close: h(94), slot: 1 }),
        ] {
            mixed
                .reserve_liable(
                    &policy_budget,
                    10_000,
                    h(n),
                    bond(u64::from(n)),
                    Some((subject.class, 0)),
                    3,
                    PalwBudgetVectorV1 { claims: 1, reward_sompi: 1, ..Default::default() },
                    1,
                    origin,
                    true,
                    &mut Vec::new(),
                )
                .unwrap();
        }
        let mut resolutions = 0;
        assert_eq!(
            mixed.exec_reservation_pruning_ceiling(|close, _, _| {
                resolutions += 1;
                Ok(if close == h(94) { 3 } else { 5 })
            }),
            Ok(Some(2))
        );
        assert_eq!(resolutions, 2);
        mixed.close(&h(6), &mut Vec::new());
        assert_eq!(
            mixed.exec_reservation_pruning_ceiling(|close, _, _| {
                assert_eq!(close, subject.source.close);
                Ok(5)
            }),
            Ok(Some(4))
        );
        outstanding.release_due(29, &mut Vec::new());
        assert_eq!(outstanding.exec_reservation_pruning_ceiling(read), Ok(Some(4)));
        outstanding.release_due(30, &mut Vec::new());
        assert_eq!(outstanding.exec_reservation_pruning_ceiling(|_, _, _| unreachable!()), Ok(None));
        tb.settle_anchor(11, true).unwrap();
        let parent_state = tb.state.clone();
        if common {
            use crate::palw_tb1::panel_reply_carrier::PanelReplayDuty;
            let mut public = TransitionBuilder::new(&parent_state, &params, false, false, false, false, &extras);
            public
                .write_class(
                    subject.class,
                    Some(PalwClassStateV2 {
                        artifact_root: h(97),
                        slash_value_per_pwu: 1,
                        pwu_rule: PalwPwuRuleV2::DerivedV1 { pwu_per_inference: 1 },
                        status: PalwClassStatusV2::Active,
                        registered_daa: 0,
                        registrant_bond: None,
                        fused_attention: false,
                    }),
                )
                .unwrap();
            super::super::common_admission::install_genesis_market(&mut public, subject.class, h(97)).unwrap();
            let profile_key = [b"FOW1G14A".as_slice(), claim.as_byte_slice()].concat();
            public.write_kernel_row_encoded_v1(court_table, &profile_key, Some(&h(82))).unwrap();
            public.write_kernel_row_encoded_v1(court_table, &court_key(b'b'), Some(&bond(1))).unwrap();
            assert!(close_final(&mut public).is_err(), "a replay approval without its selected duty cannot authorize payment");
            let mut draw = PanelReplayDuty {
                chain: h(1).as_bytes(),
                original: claim,
                original_block: h(82),
                certificate: h(88),
                deadline: final_daa,
                duty: h(89).as_bytes(),
                selected: vec![h(3), h(4)],
            };
            public.write_kernel_row_encoded_v1(court_table, &court_key(b'D'), Some(&draw)).unwrap();
            assert!(close_final(&mut public).is_err(), "the new profile requires exactly one assigned replay");
            draw.selected.pop();
            public.write_kernel_row_encoded_v1(court_table, &court_key(b'D'), Some(&draw)).unwrap();
            let before = public.state.state_root();
            let start = public.entries.len();
            // More than one Original can share a deadline. The second Final
            // can be included on the following block while its reservation lives.
            let mut waiting = public.state.clone();
            waiting.last_point = Some(at(final_daa));
            let mut late = TransitionBuilder::new(&waiting, &params, false, false, false, false, &extras);
            let later = at(final_daa + 1);
            fold_terminal_court(
                &mut late,
                Some(at(final_daa).block),
                &later,
                Qf1TerminalUpdate::SuccessFinal(Fow1SuccessfulFinalV1 { parent: at(final_daa).block, point: later, subject }),
            )
            .unwrap();
            let late_payee = subject.certified_payment(&late.state, &params, later.daa_score).unwrap();
            assert!(subject.certified_payment(&late.state, &params, final_daa).is_none());
            close_final(&mut public).unwrap();
            assert_eq!(
                late_payee.minimum_liability_until(),
                subject.certified_payment(&public.state, &params, final_daa).unwrap().minimum_liability_until()
            );
            assert!(row_of::<PalwClaimCertificationRowV1>(&public.state, &key).is_none());
            assert!(!subject.is_security_certified(&public.state, &params, final_daa));
            assert_eq!(subject.certified_payment(&public.state, &params, final_daa).unwrap().miner, bond(1));
            assert!(subject.certified_payment(&public.state, &params, final_daa - 1).is_none());
            let delta = PalwStateDeltaV2 { point: at(final_daa), entries: public.entries[start..].to_vec() };
            let undo = revert_delta_v2(&public.state, &delta, &params).unwrap();
            assert_eq!(undo.state_root(), before);
            assert!(subject.certified_payment(&undo, &params, final_daa).is_none());
            let redo = apply_delta_v2(&undo, &delta, &params).unwrap();
            assert_eq!(
                subject.certified_payment(&redo, &params, final_daa),
                subject.certified_payment(&public.state, &params, final_daa)
            );
            // Remove the fixture's fresh-mining authorization after Final. Only a
            // winner-policy close can still settle under the accepted Original.
            let genesis = super::super::qf1_terminal_court::key(b'z', &subject.class.as_bytes());
            public.write_kernel_row(court_table, genesis, None).unwrap();
            let mut class = public.state.class(&subject.class).unwrap().clone();
            class.status = PalwClassStatusV2::Dormant { since_daa: final_daa };
            public.write_class(subject.class, Some(class)).unwrap();
            assert!(!public.state.common_model_mining_authorized(subject.class, final_daa));
            assert!(subject.certified_payment(&public.state, &params, final_daa).is_none());
            let winner_close = [b"TB1WCLS1".as_slice(), subject.source.close.as_byte_slice()].concat();
            public.write_kernel_row_encoded_v1(court_table, &winner_close, Some(&h(96))).unwrap();
            assert!(subject.certified_payment(&public.state, &params, final_daa).is_some());
            let stop_key = super::super::qf1_terminal_court::key(b's', &subject.class.as_bytes());
            public.write_kernel_row_encoded_v1(court_table, &stop_key, Some(&(h(98), 1u64, 1u64))).unwrap();
            assert!(subject.certified_payment(&public.state, &params, final_daa).is_none());
            public.write_kernel_row(court_table, stop_key, None).unwrap();
            assert!(subject.certified_payment(&public.state, &params, final_daa).is_some());
            public.write_kernel_row(court_table, court_key(b'A'), None).unwrap();
            assert!(subject.certified_payment(&public.state, &params, final_daa).is_none());
        }
        let absent = Fow1SuccessfulFinalV1 { subject: missing, ..finality.clone() };
        assert!(fold_terminal_court(&mut tb, Some(at(11).block), &at(final_daa), Qf1TerminalUpdate::SuccessFinal(absent)).is_err());
        assert_eq!(tb.state.state_root(), parent_state.state_root());
        let journal_start = tb.entries.len();
        close_final(&mut tb).unwrap();
        assert_eq!(tb.state.qf1_final_work_owner(subject.work), Some(Hash64::from_bytes(subject_id)));
        let committed = tb.state.state_root();
        let delta = PalwStateDeltaV2 { point: at(final_daa), entries: tb.entries[journal_start..].to_vec() };
        let reverted = revert_delta_v2(&tb.state, &delta, &params).unwrap();
        assert_eq!(reverted.state_root(), parent_state.state_root());
        assert!(reverted.qf1_final_work_owner(subject.work).is_none());
        assert!(reverted.qf1_final_attempt_owner(&subject.source.attempt).is_none());
        assert!(row_of::<PalwClaimCertificationRowV1>(&reverted, &key).is_none());
        let reapplied = apply_delta_v2(&reverted, &delta, &params).unwrap();
        assert_eq!(reapplied.state_root(), committed);
        assert_eq!(reapplied.qf1_final_attempt_owner(&subject.source.attempt), Some(Hash64::from_bytes(subject_id)));
        assert!(close_final(&mut tb).is_err(), "a repeated Final cannot commit twice");
        assert_eq!(tb.state.state_root(), committed);
        let row: PalwClaimCertificationRowV1 = row_of(&tb.state, &key).unwrap();
        assert_eq!((row.producer_bond, row.held_reward), (palw_kernel_bond_id_v1(&bond(1)), 1200));
        assert_eq!((row.committed_daa, row.committed_span, row.anchor), (final_daa, 2, None));
        sweep_security_certification_v1(&mut tb, &at(13)).unwrap();
        assert_eq!(row_of::<PalwClaimCertificationRowV1>(&tb.state, &key).unwrap(), row);
        tb.state.round_seed_anchor = Some(PalwExecSeedAnchorV1 { span: 3, block: h(86), execution_key: h(87) });
        sweep_security_certification_v1(&mut tb, &at(14)).unwrap();
        let drawn: PalwClaimCertificationRowV1 = row_of(&tb.state, &key).unwrap();
        assert_eq!(drawn.anchor, Some((3, h(87).as_bytes())));
        assert_eq!(drawn.draws.len(), usize::from(policy.m));
        assert!(!drawn.draws.contains(&row.producer_bond));

        let vote = |n| PalwEligibilityAttestationV1 {
            version: 1,
            network: h(1).as_bytes(),
            exam: subject_id,
            verifier: palw_kernel_bond_id_v1(&bond(n)),
            verdict: PalwEligibilityVerdictV1::Reproduced,
            transcript: h(88).as_bytes(),
            claim_mismatches: Vec::new(),
        };
        let mut wrong_subject = vote(2);
        wrong_subject.exam = palw_certification_id_v1(&claim);
        assert!(try_attest_claim_certification_v1(&mut tb, &at(15), &bond(2), &wrong_subject).is_none());
        assert!(try_attest_claim_certification_v1(&mut tb, &at(15), &bond(1), &vote(1)).unwrap().is_err());
        for n in 2..=4 {
            let signed = vote(n);
            if drawn.draws.contains(&signed.verifier) {
                let duties = |s: &PalwChainStateV2, n, daa| fow1_certification_duties_v1(s, &params, &bond(n), daa);
                let owed = duties(&tb.state, n, 15);
                assert_eq!(owed.len(), 1);
                let duty = owed[0];
                assert_eq!((duty.certification_id, duty.original, duty.original_block), (signed.exam, claim, h(82)));
                assert_eq!(duty.positions as usize, drawn.draws.iter().filter(|v| **v == signed.verifier).count());
                assert_eq!(Some(duty.anchor), drawn.anchor);
                let mut dissent = signed.clone();
                dissent.claim_mismatches = vec![0];
                let mut dissent_state = TransitionBuilder::new(&tb.state, &params, false, false, false, false, &extras);
                try_attest_claim_certification_v1(&mut dissent_state, &at(15), &bond(n), &dissent).unwrap().unwrap();
                let dissent_row: PalwClaimCertificationRowV1 = row_of(&dissent_state.state, &key).unwrap();
                assert_eq!(
                    dissent_row.positive_positions(),
                    row_of::<PalwClaimCertificationRowV1>(&tb.state, &key).unwrap().positive_positions()
                );
                assert_eq!(dissent_state.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(n)), 0);
                assert!(dissent_state.state.bmr1_source(bond(n)).is_none());
                assert!(duties(&tb.state, 1, 15).is_empty());
                assert!(duties(&tb.state, n, drawn.deadline_daa).is_empty());
                assert!(duties(&reapplied, n, 15).is_empty());
                try_attest_claim_certification_v1(&mut tb, &at(15), &bond(n), &signed).unwrap().unwrap();
                assert!(duties(&tb.state, n, 15).is_empty());
                assert!(try_attest_claim_certification_v1(&mut tb, &at(15), &bond(n), &signed).unwrap().is_err());
                let locked = tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(n));
                assert!(locked > 0);
                let voted: PalwClaimCertificationRowV1 = row_of(&tb.state, &key).unwrap();
                let held_lots = crate::palw_user_status_v1::held_gate_c_lots_v1(&tb.state, &voted);
                if common {
                    let found = held_lots
                        .iter()
                        .find(|lot| lot["bond"] == crate::palw_user_views_v1::palw_bond_key_text_v1(&bond(n)))
                        .unwrap();
                    assert_eq!(found["remainingSompi"], locked);
                    assert_eq!(found["lockedDaa"], 15);
                    assert_eq!(found["lotIndex"], 1);
                    let lot = tb.state.bmr1_lot(bond(n), 1).unwrap();
                    assert_eq!((lot.model, lot.remaining, lot.purpose), (subject.class, locked, crate::palw_bmr1::Purpose::GateC));
                    assert_eq!(tb.state.bmr1_source(bond(n)).unwrap().reserved, locked);
                } else {
                    assert!(held_lots.is_empty(), "a signer lock alone cannot supply a funded BMR1 lot");
                }
            }
        }
        sweep_security_certification_v1(&mut tb, &at(18)).unwrap();
        assert!(row_of::<PalwClaimCertificationRowV1>(&tb.state, &key).unwrap().outcome.is_none());
        let awaiting_decision = tb.state.clone();
        sweep_security_certification_v1(&mut tb, &at(21)).unwrap();
        assert_eq!(
            row_of::<PalwClaimCertificationRowV1>(&tb.state, &key).unwrap().outcome,
            Some((PalwCertificationOutcomeV1::Certified, 21))
        );
        assert!(subject.is_security_certified(&tb.state, &params, 21));
        assert_eq!(subject.certified_miner(&tb.state, &params, 21), Some(bond(1)));
        // Certification at 21 and the first DAA outside the evidence window are different clocks.
        let payment = subject.certified_payment(&tb.state, &params, 21).unwrap();
        let expiry = final_daa + params.window_court();
        assert_eq!(payment.minimum_liability_until(), expiry - 1);
        let baseline = tb.state.settled_attempt_finals();
        assert_eq!(baseline, 1);
        assert_eq!(reverted.qf1_settled_at_final(subject.work), None);
        assert_eq!(reapplied.qf1_settled_at_final(subject.work), Some(baseline));
        let mut clock = tb.state.clone();
        let window = params.window_court();
        assert!(payment.check_anchor_maturity(&clock, expiry, window, None).is_ok());
        clock.settled_attempt_finals += 1;
        clock.recent_anchor_daas.push(expiry);
        assert!(payment.check_anchor_maturity(&clock, expiry, window, Some(2)).is_err());
        clock.settled_attempt_finals += 1;
        clock.recent_anchor_daas.push(expiry);
        assert!(payment.check_anchor_maturity(&clock, expiry, window, Some(2)).is_ok());
        assert!(payment.check_anchor_maturity(&clock, expiry + 2 * window, window, Some(2)).is_err());
        let owner_key = [vec![b'W'], subject.work.as_bytes().to_vec()].concat();
        let scan = |bytes: &[u8]| {
            let mut frame = crate::palw_native_resource_v1::NativeWireReaderV1::new(bytes, bytes.len() as u64);
            super::super::qf1_terminal_court::scan_row(&owner_key, &mut frame).is_ok() && frame.remaining() == 0
        };
        let route = clock.kernel_route.as_mut().unwrap();
        let receipt = &route.aux[&(court_table, owner_key.clone())];
        assert_eq!(receipt.len(), 72);
        assert!(scan(receipt) && scan(&receipt[..64]));
        assert!(!scan(&receipt[..63]) && !scan(&receipt[..71]));
        route.aux.insert((court_table, owner_key.clone()), borsh::to_vec(&Hash64::from_bytes(subject_id)).unwrap());
        let legacy = subject.certified_payment(&clock, &params, 21).unwrap();
        assert!(legacy.check_anchor_maturity(&clock, expiry, window, Some(2)).is_err());
        assert!(legacy.check_anchor_maturity(&clock, expiry, window, None).is_ok());
        clock.kernel_route.as_mut().unwrap().aux.get_mut(&(court_table, owner_key)).unwrap().push(0);
        assert!(subject.certified_payment(&clock, &params, 21).is_none());
        use crate::palw_model_market_v1::moe2::settlement::Moe2WorkerRelease;
        let release = Moe2WorkerRelease {
            reward: 100,
            miner_now: 40,
            panel_now: 10,
            liability_until: expiry - 1,
            signed_hard_deadline: expiry + 10,
            material_ttl_until: expiry + 10,
            vest_until: None,
            retire_not_before: expiry + 10,
        };
        assert!(payment.check_release(expiry - 1, &release, true).is_err());
        assert!(payment.check_release(expiry, &release, true).is_ok());
        assert!(payment.check_release(expiry, &Moe2WorkerRelease { liability_until: expiry, ..release }, true).is_err());
        assert!(payment.check_release(expiry, &Moe2WorkerRelease { liability_until: expiry - 2, ..release }, false).is_err());
        assert!(payment.check_release(expiry - 1, &release, false).is_ok());
        let vested = params.clone().with_rcore_plus_mirrors(Some(final_daa), 0, vec![]);
        let vested = subject.certified_payment(&tb.state, &vested, 21).unwrap();
        assert!(vested.check_release(expiry - 1, &release, false).is_err());
        assert!(vested.check_release(expiry, &release, false).is_ok());
        for (from, held) in [(10, true), (11, false)] {
            let rules = params.clone().with_reward_liability_horizon_from_daa(Some(from));
            let payment = subject.certified_payment(&tb.state, &rules, 21).unwrap();
            assert_eq!(payment.check_release(expiry, &release, true).is_err(), held);
            assert!(payment.check_release(expiry + 1, &release, true).is_ok());
        }
        let held = Moe2WorkerRelease { miner_now: 0, panel_now: 0, vest_until: Some(expiry), ..release };
        assert!(vested.check_release(expiry - 1, &held, false).is_ok());
        assert!(vested.check_release(expiry - 1, &held, true).is_err());
        let frozen = row_of::<PalwClaimCertificationRowV1>(&tb.state, &key).unwrap();
        for changed in [
            PalwClaimCertificationRowV1 { producer_bond: palw_kernel_bond_id_v1(&bond(4)), ..frozen.clone() },
            PalwClaimCertificationRowV1 { payout_payload: h(123).as_bytes(), ..frozen.clone() },
        ] {
            write_row(&mut tb, key.clone(), Some(&changed)).unwrap();
            assert_eq!(subject.certified_miner(&tb.state, &params, 21), None);
        }
        write_row(&mut tb, key.clone(), Some(&frozen)).unwrap();
        let certified = tb.state.clone();
        let payable = |parent: &PalwChainStateV2, current: &PalwChainStateV2, miner| {
            super::super::private_moe2_settlement::check_award_court(parent, current, &params, 21, claim, Some(subject), bond(miner))
        };
        assert!(payable(&awaiting_decision, &certified, 1).is_err(), "award cannot bootstrap from a same-block certification");
        assert!(payable(&certified, &awaiting_decision, 1).is_err());
        assert!(payable(&certified, &certified, 1).is_ok());
        assert!(
            super::super::private_moe2_settlement::check_award_court(&certified, &certified, &params, 21, claim, None, bond(1),)
                .is_err(),
            "a replay approval alone supplies no winning work"
        );
        assert!(payable(&certified, &certified, 4).is_err(), "the funding bond cannot take the miner leg");
        let mut moved_payee = certified.clone();
        moved_payee.bonds.get_mut(&bond(1)).unwrap().payout_payload = h(123);
        assert!(payable(&certified, &moved_payee, 1).is_err());
        assert_eq!(tb.state.qf1_panel_approval_block(claim), Some(h(83)));
        tb.write_kernel_row(court_table, court_key(b'A'), Some(vec![1])).unwrap();
        assert!(tb.state.qf1_panel_approval_block(claim).is_none());
        assert!(payable(&certified, &tb.state, 1).is_err());
        tb.write_kernel_row(court_table, court_key(b'A'), None).unwrap();
        assert!(payable(&certified, &tb.state, 1).is_err(), "Court withdrawal bars payment before the next sweep");
        sweep_security_certification_v1(&mut tb, &at(22)).unwrap();
        assert_eq!(
            row_of::<PalwClaimCertificationRowV1>(&tb.state, &key).unwrap().outcome,
            Some((PalwCertificationOutcomeV1::Withdrawn, 22))
        );
        assert!(!subject.is_security_certified(&tb.state, &params, 22));
        let locked = |tb: &TransitionBuilder<'_>| {
            (2..=4).map(|n| tb.state.kernel_route.as_ref().unwrap().signer_locks_of_v1(&bond(n))).sum::<u64>()
        };
        assert!(locked(&tb) > 0, "withdrawal alone does not release liability");
        if common {
            // A prior debit left only one sompi above another model's live
            // mining lot. The Gate C conviction may collect that one once.
            let seat = (2..=4).map(bond).find(|b| tb.state.bmr1_source(*b).is_some()).unwrap();
            let mut short = TransitionBuilder::new(&tb.state, &params, false, false, false, false, &extras);
            super::super::bmr1::duty_exposure(&mut short, super::super::bmr1::Duty::Producer, h(122), h(123), seat, 200, true)
                .unwrap();
            let other = short.state.bmr1_lot(seat, 2).unwrap();
            let debit = short.state.bond(&seat).unwrap().collateral - 201;
            short.slash_bond(seat, debit.into()).unwrap();
            // The conviction consumes one pending legacy ruling. A bare
            // refuted flag is not a reversible Court transition.
            let ruling = crate::palw_tb1::qf1_terminal_carrier::Qf1TerminalRuling {
                original: claim, case: at(11).block, verdict: h(124).as_bytes(), deadline: final_daa, refuted: true,
            };
            let verdict_key = [vec![b'V'], ruling.verdict.to_vec()].concat();
            short.write_kernel_row(court_table, verdict_key.clone(), Some(borsh::to_vec(&ruling).unwrap())).unwrap();
            short.write_kernel_row(court_table, court_key(b'O'), Some(borsh::to_vec(&(1u32, false)).unwrap())).unwrap();
            let before = short.state.clone();
            let first_entry = short.entries.len();
            short.write_kernel_row(court_table, verdict_key, None).unwrap();
            short.write_kernel_row(court_table, court_key(b'O'), Some(borsh::to_vec(&(0u32, true)).unwrap())).unwrap();
            sweep_security_certification_v1(&mut short, &at(23)).unwrap();
            assert_eq!(short.state.bond(&seat).unwrap().collateral, 200);
            assert_eq!(short.state.bmr1_lot(seat, 2), Some(other));
            assert_eq!(short.state.bmr1_lot(seat, 1).unwrap().remaining, 0);
            assert_eq!(short.state.bmr1_source(seat).unwrap().reserved, 200);
            let delta = PalwStateDeltaV2 { point: at(23), entries: short.entries[first_entry..].to_vec() };
            let missing_ruling = PalwStateDeltaV2 { point: at(23), entries: delta.entries[1..].to_vec() };
            assert!(revert_delta_v2(&short.state, &missing_ruling, &params).is_err());
            assert!(apply_delta_v2(&before, &missing_ruling, &params).is_err());
            assert_eq!(revert_delta_v2(&short.state, &delta, &params).unwrap().state_root(), before.state_root());
            assert_eq!(apply_delta_v2(&before, &delta, &params).unwrap().state_root(), short.state.state_root());
            sweep_security_certification_v1(&mut short, &at(24)).unwrap();
            assert_eq!(short.state.bond(&seat).unwrap().collateral, 200);
        }
        tb.write_kernel_row(court_table, court_key(b'O'), Some(borsh::to_vec(&(0u32, true)).unwrap())).unwrap();
        sweep_security_certification_v1(&mut tb, &at(23)).unwrap();
        assert_eq!(locked(&tb), 0);
        let collateral = [2, 3, 4].map(|n| tb.state.bonds[&bond(n)].collateral);
        assert!(collateral.iter().any(|&amount| amount < 10_000));
        sweep_security_certification_v1(&mut tb, &at(24)).unwrap();
        assert_eq!([2, 3, 4].map(|n| tb.state.bonds[&bond(n)].collateral), collateral);
        assert_eq!(tb.state.safe_weight, state.safe_weight);
    }
}
