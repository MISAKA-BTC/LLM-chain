//! **PALW status views (lane UX-A, read-only): what a participant needs to see past the DAA 16,600 arming** — a claim's lifecycle
//! (Final / SecurityCertified / held / void with a typed code and a plain reason, the deadline, the Gate C draws and approvals), the
//! model tier (each class's tier, `c` and `κ`), the bond budget (design ops 250–253: a bond's budget, a claim's budget, the model
//! allocation, a bond's capital assignment) and the arming status (G14 route families armed now, the pinned records and waivers).
//!
//! **Nothing here is a rule.** Every value is read through the function the fold or an existing read already uses
//! ([`crate::palw_security_certification_v1::palw_claim_certification_status_v1`], the certification row's own counters,
//! [`crate::palw_model_tier_v1::palw_model_tier_at_v1`], [`crate::palw_model_tier_v1::palw_model_tier_coefficient_permille_v1`], the
//! budget engine's rows, [`crate::palw_g14_gates_v1::PalwG14RouteMirrorV1::route_armed`]); a value the chain does not hold is `null`.
//! No rule reads these documents.

use crate::palw_bond_budget_v1::{PalwBudgetClaimRowV1, PalwBudgetVectorV1};
use crate::palw_g14_gates_v1::PalwG14RouteFamilyV1;
use crate::palw_security_certification_v1 as cert;
use crate::palw_state_v2::{PalwBondKeyV2, PalwChainStateV2, PalwClaimPhaseV2, PalwStateParamsV2};
use crate::palw_user_views_v1::{PalwUserViewClockV1, palw_bond_key_text_v1, palw_claim_phase_text_v1};
use kaspa_hashes::Hash64;
use serde_json::{Value, json};

mod deferred_custody;
mod exec_observation;
mod review_unit;
pub use review_unit::palw_selected_review_unit_v1;

/// The documents' schema version (each carries `"version"`).
pub const PALW_USER_STATUS_VERSION_V1: u32 = 1;
/// The cap on the rows a list view returns (classes, models, waivers per fence are counted whole).
pub const PALW_USER_STATUS_ROWS_V1: usize = 200;

/// What a status read is asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PalwStatusViewV1 {
    /// A chain claim id, or a kernel-route claim id (looked up when no chain claim has it).
    ClaimLifecycle(Hash64),
    ExecutorClaimsPage(PalwBondKeyV2, Option<Hash64>),
    /// One class, or every class (capped).
    ModelTier(Option<Hash64>),
    Arming,
    /// View `bond-budget` (design op 250's reader).
    BondBudget(PalwBondKeyV2),
    /// View `claim-budget` (design 251).
    ClaimBudget(Hash64),
    /// View `model-allocation` (design 252): one model, or every model row (capped).
    ModelAllocation(Option<Hash64>),
    /// View `capital-assignment` (design 253).
    CapitalAssignment(PalwBondKeyV2),
    /// Network-aware projection only, served from the selected state.
    CapitalPreflight(Box<crate::palw_bond_budget_v1::preflight::Request>),
    /// Lane J1: view `kernel-classes` — every kernel class (id, root, tier, attested).
    KernelClasses,
    /// Lane J1: view `kernel-job` — one kernel job's status and escrow.
    KernelJob(Hash64),
    /// Lane J1: view `kernel-result` — one kernel job's result tokens, provisional or certified.
    KernelResult(Hash64),
    /// RFC-0016 / RFC-0019: view `moe3-market` — MOE3 market reserves and POSITION inventory for a model.
    Moe3Market(Hash64),
    Moe3MigrationClaimsPage(Hash64, Option<Hash64>),
    Moe3Wallet(Hash64, Hash64),
    Moe3LegacyPosition(Hash64, Hash64),
    Moe3Bond(Hash64, PalwBondKeyV2),
    Moe3Award(Hash64),
    /// RFC-0017 / RFC-0019: view `bmr1-retirement` — BMR1 stop/retirement and burned sompi for a model.
    Bmr1Retirement(Hash64),
    /// RFC-0007 / RFC-0019: view `mad2-admission` — enrolled BFT admission authority and optional model admission state.
    Mad2Admission(Option<Hash64>),
}

/// **Every typed refusal / outcome code a participant can meet, with the plain reason the CLI prints.** Codes are the strings the
/// fold and the RPC already use (refusal `code`s, certification states, void reasons); the texts are explanations only.
pub const PALW_STATUS_CODE_TEXTS_V1: &[(&str, &str)] = &[
    // Admission refusals (`ClassNotRewardable.code`).
    ("G14_ROUTE_ABSENT", "the claim's family has no armed G14 public-conviction route: no reward, weight or consensus credit"),
    ("G14_JOB_VERSION_UNJUDGEABLE", "the FP job version (constraint / prefix) has no armed G14 route yet: refused at admission"),
    ("CELL_UNCOVERABLE", "the class's cell coverage has a gap: no claim on any lane is taken"),
    ("ELIG_NOT_ELIGIBLE", "the class's eligibility stage carries no reward-bearing block right"),
    ("ELIG_PROBATION_BUDGET", "the class's probation budget is spent"),
    ("G03_FRAMELESS_TIR_ORIGINAL", "a TIR original without its public frame (TFP1) is refused"),
    ("N4_NONPUBLIC_EVIDENCE", "non-public evidence (image / source ids) earns no new reward"),
    ("TIR_CLASS_CONTAINER_UNBOUND", "the TIR class is not bound to its PALWART3 container"),
    ("COURT_RETENTION_BELOW_GUARANTEE", "the node's court retention is below the guarantee the class needs"),
    // Gate C (SecurityCertified) states.
    ("not-governed", "accepted below Gate C: the released rules apply, no certification is needed"),
    ("pending", "Final reached (or not yet) and the drawn verifiers have not decided: reward held, no consensus credit yet"),
    ("certified", "SecurityCertified: k of m drawn verifiers reproduced the claim; the held reward is paid"),
    ("public-check-certified", "historical public-check outcome without Gate C credit"),
    ("not-certified", "fewer than k positive attestations by the deadline: the held reward is not paid (not a slash)"),
    ("vetoed", "the veto count of negative attestations was reached"),
    ("no-population", "the verifier pool could not fill m positions"),
    ("expired", "no draw happened by the certify-by deadline"),
    ("withdrawn", "the claim stopped being Final (voided or reversed) before a decision"),
    ("revoked", "the claim was certified, then voided: it holds no consensus credit"),
    // Void reasons (`getPalwClaims` spelling).
    ("bind_timeout", "voided: no Panel bound the claim in time"),
    ("receipt_timeout", "voided: the receipt window ended without a licence"),
    ("court_fraud", "voided: a court convicted the claim of a computation fault"),
    ("prefix_export_fraud", "voided: the producer's signed prefix export was refuted"),
    ("producer_withholding", "voided: the producer withheld material a court asked for (DA default)"),
    ("no_capable_panel", "voided: no capable Panel"),
    ("unavailable_quorum", "voided: the quorum was unavailable"),
    ("not_replay_backed", "voided: not replay-backed"),
    ("court_default", "voided: a party defaulted in court"),
    ("court_held_verdict", "voided: a held dissection's verdict"),
    ("aggregate_forfeit", "voided: the bond's aggregate forfeiture"),
    ("panel_unavailable", "voided: the Panel was unavailable (no producer fault)"),
    ("seal_unavailable", "voided: the seal was unavailable"),
    ("beacon_unavailable", "voided: the beacon was unavailable"),
    ("permissionless_no_capable_panel", "voided: no capable permissionless Panel"),
    ("work_root_expired", "voided: the work session was not ready by its expiry (uncharged)"),
    ("work_slice_proven_false", "voided: a work slice was convicted through the kernel route"),
    ("work_slice_defaulted", "voided: a work slice defaulted through the kernel route"),
    ("panel_da_disclosure_default", "voided: the PanelDa prompt was not disclosed by its deadline (a DA default, not a conviction)"),
];

/// The plain reason for `code`, if it is one this build names.
pub fn palw_status_code_text_v1(code: &str) -> Option<&'static str> {
    PALW_STATUS_CODE_TEXTS_V1.iter().find(|(c, _)| *c == code).map(|(_, t)| *t)
}

fn coded(code: &str) -> Value {
    json!({ "code": code, "text": palw_status_code_text_v1(code) })
}

fn void_code(reason: &str) -> String {
    // `PalwVoidReasonV2`'s Debug name in snake case — the spelling `getPalwClaims` uses.
    let mut out = String::new();
    for (i, ch) in reason.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            break;
        }
    }
    out
}

fn hex64(b: &[u8; 64]) -> String {
    faster_hex::hex_string(b)
}

/// Join accepted votes to the signer's claim lock and its funded BMR1 lot without scanning the bond registry.
pub(crate) fn held_gate_c_lots_v1(state: &PalwChainStateV2, row: &cert::PalwClaimCertificationRowV1) -> Vec<Value> {
    use crate::palw_g14_lane_closure_v1::{PALW_G14_LANE_CLOSURE_TABLE_V1, PalwKernelSignerLockRowV1, palw_native_attestor_lock_key_v1};
    let Some(route) = state.kernel_route_state_v1() else { return Vec::new() };
    row.attestations.iter().filter_map(|vote| {
        let key = palw_native_attestor_lock_key_v1(&vote.verifier, &row.claim);
        let lock: PalwKernelSignerLockRowV1 = route.aux_row(PALW_G14_LANE_CLOSURE_TABLE_V1, &key)?;
        if lock.claim != row.claim || crate::palw_kernel_route_v1::palw_kernel_bond_id_v1(&lock.seat) != vote.verifier {
            return None;
        }
        let lot = state.bmr1_gate_c_lot(Hash64::from_bytes(row.claim), lock.seat)?;
        (lot.held && lot.remaining > 0 && lot.model.as_bytes() == row.class_id).then(|| json!({
            "verifier": hex64(&vote.verifier), "bond": palw_bond_key_text_v1(&lot.funding),
            "lotIndex": lot.index, "remainingSompi": lot.remaining, "lockedDaa": lock.locked_daa
        }))
    }).collect()
}

fn certification_json(
    row: &cert::PalwClaimCertificationRowV1,
    policy: Option<&cert::PalwSecurityCertificationPolicyV1>,
    current_anchor_span: Option<u64>,
) -> Value {
    json!({
        "attempt": row.attempt,
        "finalDaa": row.final_daa,
        "committedDaa": row.committed_daa,
        "committedSpan": row.committed_span,
        "requiredAnchorSpan": policy.map(|p| row.committed_span.saturating_add(p.anchor_delay_spans.max(1))),
        "currentAnchorSpan": current_anchor_span,
        "certifyByDaa": policy.map(|p| row.committed_daa.saturating_add(p.certify_by_daa)),
        "anchorSpan": row.anchor.map(|(span, _)| span),
        "drawn": !row.draws.is_empty(),
        "drawnDaa": if row.draws.is_empty() { Value::Null } else { Value::from(row.drawn_daa) },
        "deadlineDaa": if row.draws.is_empty() { Value::Null } else { Value::from(row.deadline_daa) },
        "draws": row.draws.len(),
        "attestations": row.attestations.len(),
        "approvals": row.positive_positions(),
        "negatives": row.negative_positions(),
        "m": policy.map(|p| p.m),
        "k": policy.map(|p| p.k),
        "veto": policy.map(|p| p.veto),
        "heldRewardSompi": row.held_reward,
        "outcome": row.outcome.map(|(o, _)| format!("{o:?}")),
        "outcomeDaa": row.outcome.map(|(_, d)| d),
    })
}

fn capacity_audit_json(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim_id: &Hash64,
    claim: &crate::palw_state_v2::PalwClaimStateV2,
) -> Value {
    use crate::palw_audit_door_v1::{
        palw_audit_pool_of_claim_v1, palw_capacity_audit_gate_v1, palw_capacity_awaits_audit_v1, palw_capacity_claim_k_aud_v1,
    };

    let receipts = state.audit_status_of_v1(claim_id);
    let Some(audited_at) = palw_capacity_audit_gate_v1(params, claim, receipts) else {
        return json!({
            "status": if receipts.is_some() { "unknown" } else { "not-applicable" },
            "validReceipts": null, "requiredReceipts": null, "satisfied": null, "auditedAtDaa": null, "awaiting": null,
        });
    };
    // The rooted row counts distinct, accepted auditors. The fold never
    // re-evaluates these receipts against the current audit pool.
    let awaiting = palw_capacity_awaits_audit_v1(params, claim, receipts);
    let mut view = json!({
        "status": "applicable",
        "validReceipts": receipts.map_or(0, |status| status.receipts.len()),
        "requiredReceipts": palw_capacity_claim_k_aud_v1(params, claim),
        "satisfied": audited_at.is_some(),
        "auditedAtDaa": audited_at,
        "awaiting": awaiting,
    });
    if awaiting {
        view["additionalEligibleBonds"] = json!(palw_audit_pool_of_claim_v1(state, params, claim_id, claim)
            .iter()
            .filter(|bond| !receipts.is_some_and(|status| status.has_v1(bond)))
            .map(palw_bond_key_text_v1)
            .collect::<Vec<_>>());
    }
    view
}

/// **`claimLifecycle`**: a chain claim (phase, void reason with its code, Gate C state with its code, the certification row: draws,
/// approvals of k/m, deadline, held reward, outcome) or, when no chain claim has the id, a kernel-route claim's certification row and
/// its held Final reward. `None` when neither is held.
pub fn palw_claim_lifecycle_json_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim_id: &Hash64,
    clock: &PalwUserViewClockV1,
) -> Option<Value> {
    claim_lifecycle_with_cut_v1(state, params, claim_id, clock, None)
}

fn claim_lifecycle_with_cut_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    claim_id: &Hash64,
    clock: &PalwUserViewClockV1,
    cut: Option<u64>,
) -> Option<Value> {
    use crate::palw_producer_v2::palw_producer_class_hold_v1;

    let rfc18 = params.rfc0018_v1();
    let policy = rfc18.map(|m| &m.certification);
    let now = clock.next_daa;
    if let Some(claim) = state.claim(claim_id) {
        let (phase, phase_daa, void) = palw_claim_phase_text_v1(&claim.phase);
        let void_code = void.as_deref().map(void_code);
        let status = cert::palw_claim_certification_status_v1(state, params, claim_id, claim);
        let row = state.kernel_route_state_v1().and_then(|route| {
            route.aux_row::<cert::PalwClaimCertificationRowV1>(
                cert::PALW_SECURITY_CERTIFICATION_TABLE_V1,
                &cert::certification_claim_key_v1(&cert::palw_certification_id_v1(claim_id)),
            )
        });
        let final_reached = matches!(claim.phase, PalwClaimPhaseV2::Final { .. });
        let held = final_reached && status == "pending";
        let fused = state.class(&claim.class_id).is_some_and(|c| c.fused_attention);
        let attempt_refusal = crate::palw_g14_gates_v1::palw_g14_route_attempt_refusal_for_class_v1(params, now, fused);
        // This is the same class authorization predicate as the MAD2 view.
        // It does not inspect a proposed producer bond, capacity, or a Ticket.
        let mining_hold = palw_producer_class_hold_v1(state, claim.class_id, now, true, cut);
        let mut reasons = Vec::new();
        if let Some(code) = &void_code {
            reasons.push(coded(code));
        }
        reasons.push(coded(status));
        return Some(json!({
            "version": PALW_USER_STATUS_VERSION_V1,
            "kind": "palwClaimLifecycle",
            "tipBlock": state.last_point().map(|p| p.block.to_string()),
            "route": "chain",
            "verificationRoute": if params.model_panel_one_governs_v1(claim.accepted_daa) { "g14ModelPanelOne" } else { "historicalPanel" },
            "panelSeatCount": state.panel(claim_id).map(|p| p.seats.len()),
            "approvalBasis": claim.rcore.basis_k,
            "nowDaa": now,
            "claimId": claim_id.to_string(),
            "classId": claim.class_id.to_string(),
            "bond": palw_bond_key_text_v1(&claim.bond),
            "phase": phase,
            "phaseDaa": phase_daa,
            "final": final_reached,
            "voided": void_code.is_some(),
            "voidCode": void_code,
            "gateCGoverns": crate::palw_rfc0018_v1::palw_gate_c_governs_v1(params, claim),
            "securityCertified": status == "certified",
            "certificationCode": status,
            "held": held,
            "certification": row.as_ref().map(|r| {
                let mut view = certification_json(r, policy, state.round_seed_anchor().map(|anchor| anchor.span));
                view["heldAttestorLots"] = json!(held_gate_c_lots_v1(state, r));
                view
            }),
            "capacityAudit": capacity_audit_json(state, params, claim_id, claim),
            "newAttemptOfClassNow": match &attempt_refusal {
                Some(why) => json!({ "admitted": false, "code": crate::palw_g14_gates_v1::PALW_G14_ROUTE_ABSENT_CODE_V1, "why": why }),
                None => json!({ "admitted": true }),
            },
            "newAttemptOfClassNowScope": "g14-route-only",
            "miningAuthorization": {
                "scope": "common-model-policy",
                "authorized": mining_hold.is_none(),
                "why": mining_hold.map(|hold| hold.detail(claim.class_id)),
            },
            "reasons": reasons,
        }));
    }
    let kernel = claim_id.as_bytes();
    let row = cert::palw_kernel_claim_certification_row_v1(state, &kernel);
    let hold = cert::palw_kernel_claim_reward_hold_v1(state, &kernel);
    if row.is_none() && hold.is_none() {
        return None;
    }
    let code = match row.as_ref().and_then(|r| r.outcome) {
        None => "pending",
        Some((cert::PalwCertificationOutcomeV1::Certified, _)) => "certified",
        Some((cert::PalwCertificationOutcomeV1::PublicCheckCertified, _)) => "public-check-certified",
        Some((cert::PalwCertificationOutcomeV1::NotCertified, _)) => "not-certified",
        Some((cert::PalwCertificationOutcomeV1::Vetoed, _)) => "vetoed",
        Some((cert::PalwCertificationOutcomeV1::NoPopulation, _)) => "no-population",
        Some((cert::PalwCertificationOutcomeV1::Expired, _)) => "expired",
        Some((cert::PalwCertificationOutcomeV1::Withdrawn, _)) => "withdrawn",
    };
    Some(json!({
        "version": PALW_USER_STATUS_VERSION_V1,
        "kind": "palwClaimLifecycle",
        "route": "kernel",
        "reviewSeat": state.last_point().and_then(|point| palw_selected_review_unit_v1(state, *claim_id, point.block).ok().flatten()),
        "tipBlock": state.last_point().map(|p| p.block.to_string()),
        "nowDaa": now,
        "claimId": claim_id.to_string(),
        "final": row.is_some() || hold.is_some(),
        "securityCertified": cert::palw_kernel_claim_security_certified_v1(state, &kernel),
        "certificationCode": code,
        "held": hold.is_some(),
        "heldReward": hold.as_ref().map(|h| json!({
            "amountSompi": h.amount, "heldDaa": h.held_daa, "producerBond": hex64(&h.producer_bond), "posterBond": hex64(&h.poster_bond),
        })),
        "certification": row.as_ref().map(|r| certification_json(r, policy, state.round_seed_anchor().map(|anchor| anchor.span))),
        "capacityAudit": {
            "status": "unknown", "validReceipts": null, "requiredReceipts": null,
            "satisfied": null, "auditedAtDaa": null, "awaiting": null,
        },
        "reasons": [coded(code)],
    }))
}

fn tier_row(state: &PalwChainStateV2, params: &PalwStateParamsV2, class_id: &Hash64, now: u64) -> Value {
    use crate::palw_model_tier_v1 as tier;
    let t = tier::palw_model_tier_at_v1(state, params, class_id, now);
    let source = match t {
        tier::PalwModelTierV1::Approved(tier::PalwTierSourceV1::GenesisAssembly) => json!("genesis-assembly"),
        tier::PalwModelTierV1::Approved(tier::PalwTierSourceV1::GenesisList) => json!("genesis-catalog"),
        tier::PalwModelTierV1::Approved(tier::PalwTierSourceV1::AnnualFork { edition, from_daa }) => {
            json!({ "annualEdition": edition, "fromDaa": from_daa })
        }
        tier::PalwModelTierV1::Registered => Value::Null,
    };
    json!({
        "classId": class_id.to_string(),
        "held": state.class(class_id).is_some(),
        "tier": t.name(),
        "source": source,
        "cPermille": tier::palw_model_tier_coefficient_permille_v1(params.model_tier_v1(), t, now),
    })
}

/// **`modelTier`**: whether the tier fence is in force, `c` and `κ`, the catalog editions, and each class's tier (one class, or every
/// class the state holds, capped).
pub fn palw_model_tier_json_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    class: Option<&Hash64>,
    now: u64,
) -> Option<Value> {
    let mirror = params.model_tier_v1();
    let (rows, total): (Vec<Value>, usize) = match class {
        Some(c) => {
            state.class(c)?;
            (vec![tier_row(state, params, c, now)], 1)
        }
        None => (
            state.classes_iter().take(PALW_USER_STATUS_ROWS_V1).map(|(id, _)| tier_row(state, params, id, now)).collect(),
            state.classes_iter().count(),
        ),
    };
    Some(json!({
        "version": PALW_USER_STATUS_VERSION_V1,
        "kind": "palwModelTier",
        "coefficientSource": "historicalTierView",
        "nowDaa": now,
        "fence": mirror.map(|m| json!({
            "fromDaa": m.from_daa,
            "active": m.active_at(now),
            "registeredCPermille": m.registered_permille,
            "kappaPermille": m.registered_cap_permille,
            "catalogEditions": m.catalogs.editions.iter().map(|e| json!({ "activationDaa": e.activation_daa })).collect::<Vec<_>>(),
        })),
        "classCount": total,
        "truncated": total > rows.len(),
        "classes": rows,
        "notes": ["Historical tier data only. Use model-allocation for the selected epoch. Claim verification follows the original acceptance contract."],
    }))
}

const G14_FAMILIES: &[(PalwG14RouteFamilyV1, &str)] = &[
    (PalwG14RouteFamilyV1::LegacyPanelAttempt, "legacyPanelAttempt"),
    (PalwG14RouteFamilyV1::LegacyFusedLeaf, "legacyFusedLeaf"),
    (PalwG14RouteFamilyV1::FpSelection, "fpSelection"),
    (PalwG14RouteFamilyV1::FpConstraint, "fpConstraint"),
    (PalwG14RouteFamilyV1::FpPrefix, "fpPrefix"),
    (PalwG14RouteFamilyV1::FpTokenizer, "fpTokenizer"),
    (PalwG14RouteFamilyV1::NonPublicEvidence, "nonPublicEvidence"),
    (PalwG14RouteFamilyV1::KernelRoutePanelOne, "kernelRoutePanelOne"),
    (PalwG14RouteFamilyV1::FpPanelDaDisclosure, "fpPanelDaDisclosure"),
];

/// **`arming`**: each G14 route family — the fences it needs and whether it is armed for a claim accepted now (framed and unframed) —,
/// Gate C's height and policy, and the pinned arming records and typed waivers this binary carries (grouped by fence).
pub fn palw_arming_json_v1(params: &PalwStateParamsV2, now: u64) -> Value {
    let mirror = params.g14_route_required_v1();
    let mut families: Vec<Value> = G14_FAMILIES
        .iter()
        .map(|(f, name)| {
            json!({
                "family": name,
                "fences": crate::palw_g14_gates_v1::palw_g14_route_family_fences_v1(*f),
                "armed": mirror.map(|m| m.route_armed(*f, now, false)),
                "newClaims": !params.model_panel_one_governs_v1(now) || !matches!(f, PalwG14RouteFamilyV1::LegacyPanelAttempt | PalwG14RouteFamilyV1::LegacyFusedLeaf),
                "armedFramed": mirror.map(|m| m.route_armed(*f, now, true)),
            })
        })
        .collect();
    families.push(json!({
        "family": "g14ModelPanelOne",
        "fromDaa": params.model_panel_one_from_daa(),
        "armed": params.model_panel_one_governs_v1(now) && crate::palw_g14_gates_v1::palw_g14_route_attempt_refusal_v1(params, now).is_none(),
        "allModels": true,
        "seatCount": 1,
        "scope": "whole-claim",
        "modelReviewRequired": false,
    }));
    let mut by_fence: std::collections::BTreeMap<&str, (u64, usize, usize, usize)> = Default::default();
    for w in crate::palw_t12_18400_records_v1::PALW_T12_18400_WAIVERS_V1 {
        let e = by_fence.entry(w.fence).or_insert((w.activation_daa, 0, 0, 0));
        e.1 += 1;
        match w.kind {
            // F1 kinds (ACT2): skipped drills and unrun node E2Es count as "not run"; estimates / agent review only in the total.
            crate::palw_arming_waiver_v1::PalwArmingWaiverKindV1::DrillSkipped
            | crate::palw_arming_waiver_v1::PalwArmingWaiverKindV1::E2ENotRun => e.2 += 1,
            crate::palw_arming_waiver_v1::PalwArmingWaiverKindV1::UserDecision => e.3 += 1,
            crate::palw_arming_waiver_v1::PalwArmingWaiverKindV1::ProvisionalEstimate
            | crate::palw_arming_waiver_v1::PalwArmingWaiverKindV1::AgentReview => {}
        }
    }
    let waivers: Vec<Value> = by_fence
        .iter()
        .map(|(fence, (daa, n, not_run, decision))| {
            json!({ "fence": fence, "activationDaa": daa, "waivers": n, "notRun": not_run, "userDecision": decision })
        })
        .collect();
    let rfc18 = params.rfc0018_v1();
    json!({
        "version": PALW_USER_STATUS_VERSION_V1,
        "kind": "palwArming",
        "nowDaa": now,
        "g14RouteRequired": mirror.map(|m| json!({ "fromDaa": m.from_daa, "governs": m.governs(now) })),
        "routeFamilies": families,
        "gateC": rfc18.map(|m| json!({
            "fromDaa": m.gate_c_from_daa,
            "inForce": m.gate_c_at(now),
            "m": m.certification.m,
            "k": m.certification.k,
            "veto": m.certification.veto,
            "attestWindowDaa": m.certification.attest_window_daa,
            "certifyByDaa": m.certification.certify_by_daa,
            "prosecutionWindowDaa": m.certification.prosecution_window_daa,
        })),
        "records": {
            "g14": crate::palw_g14_gates_v1::PALW_G14_ARMING_RECORDS_V1.len(),
            "kernelRoute": crate::palw_kernel_route_arming_v1::PALW_KERNEL_ROUTE_ARMING_RECORDS_V1.len(),
            "rfc0018": crate::palw_rfc0018_v1::PALW_RFC0018_ARMING_RECORDS_V1.len(),
            "modelTier": crate::palw_model_tier_v1::PALW_MODEL_TIER_ARMING_RECORDS_V1.len(),
        },
        "waivers": waivers,
        "notes": ["every waiver records a requirement that was NOT run as pinned evidence (or a user decision); it is never a pass"],
    })
}

fn vector_json(v: &PalwBudgetVectorV1) -> Value {
    json!({
        "claims": v.claims,
        "blockUnits": v.block_units,
        "rewardSompi": v.reward_sompi,
        "finalWeight": v.final_weight.to_string(),
        "roundRights": v.round_rights,
    })
}

fn budget_fence(params: &PalwStateParamsV2, now: u64) -> Value {
    match params.bond_budget() {
        None => json!({ "status": "fence dormant" }),
        Some(m) => json!({
            "status": if m.active_at(now) { "active" } else { "scheduled" },
            "fromDaa": m.from_daa,
            "allocationFromDaa": m.allocation.as_ref().map(|(from, _)| *from),
            "allocationEpoch": m.allocation_epoch_at(now),
        }),
    }
}

fn budget_doc(kind: &str, params: &PalwStateParamsV2, now: u64, body: Value) -> Value {
    let mut doc = json!({
        "version": PALW_USER_STATUS_VERSION_V1,
        "kind": kind,
        "nowDaa": now,
        "fence": budget_fence(params, now),
    });
    if let (Value::Object(d), Value::Object(b)) = (&mut doc, body) {
        d.extend(b);
    }
    doc
}

fn claim_budget_json(row: &PalwBudgetClaimRowV1) -> Value {
    json!({
        "bond": palw_bond_key_text_v1(&row.bond),
        "model": row.model.map(|(m, epoch)| json!({ "model": m.to_string(), "epoch": epoch })),
        "acceptedDaa": row.accepted_daa,
        "reuseNotBefore": row.reuse_not_before,
        "reserved": vector_json(&row.reserved),
        "consumed": vector_json(&row.consumed),
        "open": row.open,
        "inWindow": row.in_window,
        "live": row.live,
        "origin": format!("{:?}", row.origin),
        "liabilitySompi": row.liability_sompi.to_string(),
    })
}

/// **View `bond-budget`**: a bond's capital, caps, window, open claims and next release. `None` for a bond the registry
/// does not hold; the engine's figures are `null` until the fence's first block.
pub fn palw_bond_budget_json_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    bond: &PalwBondKeyV2,
    now: u64,
) -> Option<Value> {
    let reg = state.bond(bond)?;
    let engine = state.bond_budget();
    let caps = params.bond_budget().map(|m| state.bond_budget_caps_v1(&m.policy, bond));
    let row = engine.and_then(|b| b.bond_row(bond));
    Some(budget_doc(
        "palwBondBudget",
        params,
        now,
        json!({
            "bond": palw_bond_key_text_v1(bond),
            "capitalSompi": reg.collateral,
            "engine": engine.is_some(),
            "caps": caps.as_ref().map(vector_json),
            "window": row.map(|r| vector_json(&r.window)),
            "openClaims": row.map(|r| r.open_claims),
            "latestReleaseDaa": row.map(|r| r.latest_release_daa),
            "openLiabilitySompi": row.map(|r| r.open_liability_sompi.to_string()),
            "openFinalWeight": row.map(|r| r.open_final_weight.to_string()),
            "liabilityHoldUntil": row.map(|r| r.liability_hold_until),
            "withdrawalHeld": state.bond_budget_window_holds(bond, now),
        }),
    ))
}

/// **View `claim-budget`**: a claim's reservation, consumption, `reuse_not_before` and model/epoch. `None` without a row.
pub fn palw_claim_budget_json_v1(state: &PalwChainStateV2, params: &PalwStateParamsV2, claim: &Hash64, now: u64) -> Option<Value> {
    let row = state.bond_budget()?.claim_row(claim)?;
    Some(budget_doc(
        "palwClaimBudget",
        params,
        now,
        json!({
            "claimId": claim.to_string(),
            "row": claim_budget_json(row),
            "finalWeightGranted": state.bond_budget_final_weight(claim).map(|w| w.to_string()),
        }),
    ))
}

/// **View `model-allocation`**: the epoch, `ΣA`, accrued, and per model `S_m`, `A_m`, `available_m`, `reserved_m` with the
/// model's tier and `c_m` (one model, or every row, capped). Answers with the fence status even before the engine exists.
pub fn palw_model_allocation_json_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Option<&Hash64>,
    now: u64,
) -> Option<Value> {
    palw_model_allocation_with_network_v1(state, params, model, now, None)
}

pub fn palw_model_allocation_with_network_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Option<&Hash64>,
    now: u64,
    network: Option<&crate::config::params::Params>,
) -> Option<Value> {
    palw_model_allocation_with_history_v1(state, params, model, now, network, |_| None, |_, _, _| None)
}

/// Status only. Header coordinates and historical EXEC bodies must come
/// from the selected native reader. A pruned record is not a negative vote.
pub fn palw_model_allocation_with_history_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Option<&Hash64>,
    now: u64,
    network: Option<&crate::config::params::Params>,
    header: impl Fn(Hash64) -> Option<(u64, u64)>,
    slot: impl Fn(Hash64, u64, Hash64) -> Option<(Hash64, crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot)>,
) -> Option<Value> {
    palw_model_allocation_with_anchors_v1(state, params, model, now, network, header, slot, None)
}

/// Reopen a selected post-state and, for a past block, its immediate selected successor.
/// A read may still fail after the visit if the selected history changed.
pub type FirstExecHistoryV1<'a> = dyn Fn(
    Hash64, Hash64, &mut dyn FnMut(&PalwChainStateV2, Option<Hash64>) -> std::io::Result<()>,
) -> std::io::Result<()> + 'a;

#[allow(clippy::too_many_arguments)]
pub fn palw_model_allocation_with_anchors_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Option<&Hash64>,
    now: u64,
    network: Option<&crate::config::params::Params>,
    header: impl Fn(Hash64) -> Option<(u64, u64)>,
    slot: impl Fn(Hash64, u64, Hash64) -> Option<(Hash64, crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot)>,
    history: Option<&FirstExecHistoryV1<'_>>,
) -> Option<Value> {
    palw_model_allocation_with_slots_v1(state, params, model, now, network, header,
        |block, index, key| {
            let (preparation, slot) = slot(block, index, key)?;
            Some(crate::palw_tb1::exec_close_carrier::ObservedExecSlot { preparation, slot, paid: None })
        }, history)
}

/// Normal selected reader. Older callers that retained only a quote
/// can still observe J, but cannot reconstruct its paid PREPARED terms.
#[allow(clippy::too_many_arguments)]
pub fn palw_model_allocation_with_slots_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    model: Option<&Hash64>,
    now: u64,
    network: Option<&crate::config::params::Params>,
    header: impl Fn(Hash64) -> Option<(u64, u64)>,
    slot: impl Fn(Hash64, u64, Hash64) -> Option<crate::palw_tb1::exec_close_carrier::ObservedExecSlot>,
    history: Option<&FirstExecHistoryV1<'_>>,
) -> Option<Value> {
    use crate::palw_bond_budget_v1::first_exec;
    let engine = state.bond_budget();
    if let Some(book) = engine.filter(|book| book.header.allocation.is_some())
        && !first_exec::observed_roll_matches(book, params.bond_budget()?, state.last_point()?.daa_score.min(now))
    {
        return None;
    }
    let policy = params.bond_budget().and_then(|mirror| mirror.allocation_at(now));
    let is_model = |row: &crate::palw_bond_budget_v1::PalwModelBudgetRowV1| {
        !crate::palw_bond_budget_v1::PalwBondBudgetStateV1::is_allocation_aux_row_v1(row)
    };
    let base_class = params.base_class_id();
    let base_model = state.class(&base_class).and_then(|class| {
        // The view has no candidate ownership fence. Quote the base producer only when both lookups agree.
        let model = |active| state.artifact_line_of_root(&base_class, &class.artifact_root, active).unwrap_or(base_class);
        let current = model(true);
        (current == model(false)).then_some(current)
    });
    let base_attempt_has_block_room = base_model.map(|id| {
        engine.zip(params.bond_budget()).is_none_or(|(budget, mirror)| {
            budget.check_model_block_room_v1(mirror, &id, now, crate::palw_bond_budget_v1::PALW_BUDGET_BLOCK_UNIT_V1).is_ok()
        })
    });
    let epoch = engine.and_then(|b| b.header.allocation);
    let candidate_epoch = params.bond_budget().and_then(|mirror| mirror.allocation_epoch_at(now));
    let roll_pending = candidate_epoch.is_some() && candidate_epoch != epoch.map(|e| e.index);
    let cut = network.and_then(|params| params.palw_current_protocol_cut());
    let ready = params.first_exec_at(now).and_then(|_| first_exec::current_ready(state, now).ok());
    let selected_ready = std::cell::LazyCell::new(|| {
        let daa = state.last_point()?.daa_score;
        params.first_exec_at(daa)?;
        if now == daa { ready } else { first_exec::current_ready(state, daa).ok() }
    });
    let debits = std::cell::LazyCell::new(|| {
        let ordinary = matches!(params.first_exec_schedule(), Some(first_exec::Schedule::Genesis(..)));
        engine.map(|b| first_exec::selected_debits(b, model, ordinary))
    });
    let measurements = std::cell::RefCell::new(std::collections::BTreeMap::new());
    let observe_exec = |id| {
        let authorized = state.model_mining_authorized_at_cut(id, now, cut);
        let mut value = first_exec::intake_view(engine?, id, roll_pending, authorized, ready)?;
        let mut cache = measurements.borrow_mut();
        value["measurement"] = cache.entry(id).or_insert_with(|| {
            let debit = debits.as_ref().and_then(|all| all.get(&id)).copied();
            // Never fan out history walks across an unfiltered market listing.
            let reader = history.filter(|_| model == Some(&id));
            exec_observation::read(state, params, id, debit, &header, &slot, &value, reader, network, |daa| {
                let current = first_exec::current_pool(engine?, params.bond_budget()?, daa);
                let permitted = state.model_mining_authorized_at_cut(id, daa, cut);
                first_exec::intake_view(engine?, id, !current, permitted, *selected_ready)?["budgetReady"].as_bool()
            })
        }).clone();
        Some(value)
    };
    // The first selected block can skip the boundary DAA. The next roll
    // remains anchored to the original fence, including while it is pending.
    let next_boundary = epoch.zip(params.bond_budget()).filter(|_| policy.is_some())
        .and_then(|(e, mirror)| mirror.next_allocation_boundary(e.start_daa));
    // The row's weight was frozen when this epoch rolled. A prospective DAA
    // may already be across the fence while the selected parent still holds the prior roll.
    let uniform_epoch = epoch.filter(|e| {
        e.start_daa > 0
            && state.last_point().is_some_and(|tip| e.start_daa <= tip.daa_score)
            && params.bond_budget().and_then(|b| b.allocation_at(e.start_daa)).is_some_and(|p| p.equal_weights() || p.average.is_some())
            && network.is_some_and(|p| p.palw_common_admission_active_at(e.start_daa))
    });
    // Return only a split actually committed by the selected parent.
    // An upcoming roll is never an existing grant.
    let first_pool = epoch.and_then(|e| {
        use crate::palw_bond_budget_v1::first_lead;
        let b = engine?;
        let (blocks, dedicated) = first_lead::split(b, e.index, true)?;
        let (reward, reserved) = first_lead::split(b, e.index, false)?;
        let mut pool = json!({
            "epoch": e.index, "totalBlockUnits": blocks, "firstBlockUnits": dedicated,
            "totalRewardSompi": reward, "firstRewardSompi": reserved,
            "ordinaryAccruedSompi": first_lead::ordinary(b, e.index, e.accrued_sompi, false),
        });
        if first_lead::actual_carve(b, e.index) {
            pool["rewardBasis"] = json!("actualCarveV2");
            pool["totalRewardSompi"] = json!(e.accrued_sompi);
        }
        Some(pool)
    });
    let model_json = |id: &Hash64, row: &crate::palw_bond_budget_v1::PalwModelBudgetRowV1| {
        let tier = crate::palw_model_tier_v1::palw_model_tier_of_model_v1(state, params, id, now);
        let raw_coefficient = crate::palw_model_tier_v1::palw_model_tier_coefficient_permille_v1(params.model_tier_v1(), tier, now);
        let uniform = uniform_epoch.is_some_and(|e| row.epoch == e.index);
        let mut value = json!({
            "model": id.to_string(),
            "epoch": row.epoch,
            "capitalSompi": row.capital.to_string(),
            "weight": row.weight.to_string(),
            "reservedSompi": row.reserved_sompi,
            "availableSompi": engine.map(|b| b.model_available(id)),
            "availableBlockUnits": engine.zip(policy).filter(|_| !roll_pending).and_then(|(b, p)| b.model_block_room_v1(p, id, now)),
            "tier": tier.name(),
            "historicalTierCPermille": raw_coefficient,
            "cPermille": if uniform { crate::palw_model_tier_v1::PALW_MODEL_TIER_APPROVED_PERMILLE_V1 } else { raw_coefficient },
            "coefficientSource": if uniform { "commonAdmissionEpoch" } else { "historicalTierView" },
        });
        if let Some(v) = observe_exec(*id) {
            value["firstExec"] = v;
        }
        if first_pool.is_some() && let Some(b) = engine {
            use crate::palw_bond_budget_v1::first_lead;
            value["firstLead"] = match first_lead::selected_plan(params, state, b, now, *id) {
                Ok(Some(plan)) => json!({
                    "decision": plan.decision(b), "firstId": plan.first_id.to_string(),
                    "ownerEpoch": plan.owner_epoch, "expiresExclusive": plan.expires_exclusive,
                    "marketPosition": plan.market_position, "rewardSompi": plan.reward_sompi,
                    "usable": !roll_pending && plan.usable(b, now),
                }),
                Ok(None) => Value::Null,
                Err(_) => json!({"decision": "inconsistent", "usable": false}),
            };
        }
        value
    };
    let (rows, total): (Vec<Value>, usize) = match (engine, model) {
        (Some(b), Some(m)) => (b.models.get(m).filter(|r| is_model(r)).map(|r| vec![model_json(m, r)]).unwrap_or_default(), 1),
        (Some(b), None) => {
            let mut rows = Vec::new();
            let mut count = 0;
            for (id, row) in b.models.iter().filter(|(_, row)| is_model(row)) {
                count += 1;
                if rows.len() < PALW_USER_STATUS_ROWS_V1 {
                    rows.push(model_json(id, row));
                }
            }
            (rows, count)
        }
        (None, _) => (Vec::new(), 0),
    };
    let exec_pool = engine.and_then(|b| first_exec::pool_view_with(b, model, PALW_USER_STATUS_ROWS_V1, observe_exec));
    if model.is_some() && rows.is_empty() && engine.is_some() && exec_pool.is_none() {
        return None;
    }
    let mut result = budget_doc(
        "palwModelAllocation",
        params,
        now,
        json!({
            "engine": engine.is_some(),
            "epoch": epoch.map(|e| json!({
                "index": e.index, "startDaa": e.start_daa, "sumA": e.sum_a.to_string(), "accruedSompi": e.accrued_sompi,
            })),
            "tipBlock": state.last_point().map(|point| point.block.to_string()),
            "baseAttemptHasBlockRoom": base_attempt_has_block_room,
            "baseAttemptBudgetModel": base_model.map(|id| id.to_string()),
            "blockUnitsPerBlock": crate::palw_bond_budget_v1::PALW_BUDGET_BLOCK_UNIT_V1,
            "allocationRollPending": roll_pending,
            "nextAllocationEpochDaa": next_boundary,
            "modelCount": total,
            "truncated": total > rows.len(),
            "models": rows,
        }),
    );
    if let Some(pool) = exec_pool {
        result["firstExecPool"] = pool;
        if model.is_some() && result["models"].as_array().is_some_and(Vec::is_empty) {
            result["modelCount"] = json!(0);
            result["truncated"] = json!(false);
        }
    }
    if let Some(pool) = first_pool {
        result["firstLeadPool"] = pool;
    }
    Some(result)
}

/// **View `capital-assignment`**: a bond's effective and pending assignments and their sequence. `None` for a bond the
/// registry does not hold.
pub fn palw_capital_assignment_json_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    bond: &PalwBondKeyV2,
    now: u64,
) -> Option<Value> {
    let registered = state.bond(bond)?;
    let row = state.bond_budget().and_then(|b| b.assignment_row(bond));
    let promotion = row.filter(|row| row.pending.is_some()).and_then(|row| {
        let (from, policy) = params.bond_budget()?.allocation.as_ref()?;
        if now < *from {
            return None;
        }
        let epoch = policy.assignment_promotion_epoch(row.pending_since_epoch);
        Some((epoch, epoch.checked_mul(policy.epoch_daa)?.checked_add(*from)?))
    });
    let pairs =
        |v: &Vec<(Hash64, u64)>| v.iter().map(|(m, a)| json!({ "model": m.to_string(), "amountSompi": a })).collect::<Vec<_>>();
    Some(budget_doc(
        "palwCapitalAssignment",
        params,
        now,
        json!({
            "bond": palw_bond_key_text_v1(bond),
            "tipBlock": state.last_point().map(|point| point.block.to_string()),
            "bondActive": matches!(registered.status, crate::palw_state_v2::PalwBondStatusV2::Active),
            "assigned": row.is_some(),
            "sequence": row.map(|r| r.sequence),
            "effective": row.map(|r| pairs(&r.effective)),
            "pending": row.and_then(|r| r.pending.as_ref().map(pairs)),
            "pendingSinceEpoch": row.map(|r| r.pending_since_epoch),
            "pendingPromotionEpoch": promotion.map(|(epoch, _)| epoch),
            "pendingPromotionDaa": promotion.map(|(_, daa)| daa),
        }),
    ))
}

/// **The one dispatcher** the consensus read calls (`palw_status_view_v1`).
pub fn palw_status_view_json_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    view: PalwStatusViewV1,
    clock: &PalwUserViewClockV1,
) -> Option<Value> {
    palw_status_view_with_cut_v1(state, params, view, clock, None)
}

/// Compatibility entry point. The node uses the fallible read so an invalid
/// custody record becomes a selected-state error, not a payment estimate.
pub fn palw_status_view_with_cut_v1(
    state: &PalwChainStateV2, params: &PalwStateParamsV2, view: PalwStatusViewV1,
    clock: &PalwUserViewClockV1, cut: Option<u64>,
) -> Option<Value> {
    palw_status_view_checked_with_cut_v1(state, params, view, clock, cut).ok().flatten()
}

pub fn palw_status_view_checked_with_cut_v1(
    state: &PalwChainStateV2, params: &PalwStateParamsV2, view: PalwStatusViewV1,
    clock: &PalwUserViewClockV1, cut: Option<u64>,
) -> Result<Option<Value>, crate::palw_state_v2::PalwStateV2Error> {
    palw_status_view_checked_with_fees_v1(state, params, view, clock, cut, false)
}

pub fn palw_status_view_checked_with_fees_v1(
    state: &PalwChainStateV2, params: &PalwStateParamsV2, view: PalwStatusViewV1,
    clock: &PalwUserViewClockV1, cut: Option<u64>, burn_only: bool,
) -> Result<Option<Value>, crate::palw_state_v2::PalwStateV2Error> {
    match view {
        PalwStatusViewV1::Moe3Wallet(model, payer) => {
            let (exists, atoms) = state.moe3_wallet_status(model, payer)?;
            return Ok(Some(json!({
                "version": PALW_USER_STATUS_VERSION_V1, "kind": "palwMoe3Wallet",
                "selectedBlock": state.last_point().map(|p| p.block), "model": model, "payer": payer,
                "marketExists": exists, "atoms": atoms.to_string(),
            })));
        }
        PalwStatusViewV1::Moe3Bond(model, bond) => {
            let (exists, atoms) = state.moe3_bond_status(model, bond)?;
            return Ok(Some(json!({
                "version": PALW_USER_STATUS_VERSION_V1, "kind": "palwMoe3Bond",
                "selectedBlock": state.last_point().map(|p| p.block), "model": model,
                "bond": crate::palw_user_views_v1::palw_bond_key_text_v1(&bond),
                "payoutPayload": state.bond(&bond).map(|b| b.payout_payload),
                "marketExists": exists, "atoms": atoms.to_string(),
            })));
        }
        _ => {}
    }
    let custody = match view {
        PalwStatusViewV1::Moe3Award(claim) => state.moe3_deferred_custody_view(claim)?,
        _ => None,
    };
    let total = custody.as_ref().map(|_| state.moe3_total_worker_forfeit()).transpose()?;
    let mut doc = palw_status_view_unchecked_with_cut_v1(state, params, view.clone(), clock, cut, burn_only);
    if let (Some(doc), Some(custody), Some(total)) = (doc.as_mut(), custody, total) {
        deferred_custody::apply(doc, custody, total);
    }
    if let (PalwStatusViewV1::Moe3Award(claim), Some(doc)) = (view, doc.as_mut()) {
        use crate::palw_state_v2::PalwStateV2Error::DeltaMismatch;
        if let Some(facts) = state.moe3_gc2_award_observation(claim).map_err(DeltaMismatch)? {
            doc["gc2Reward"] = facts;
        }
        if doc["receipt"].is_object() {
            let recipient = state.moe3_award_position_destination(claim).map_err(DeltaMismatch)?;
            doc["receipt"]["positionDestination"] = json!(if recipient.is_some() { "wallet" } else { "bond" });
            doc["receipt"]["positionRecipient"] = json!(recipient);
        }
    }
    Ok(doc)
}

// Report an observed empty allocation epoch separately from an absent
// model row. This is not a grant: all ordinary per-bond checks still apply.
fn selected_allocation_bootstrap(
    budget: &crate::palw_bond_budget_v1::PalwBondBudgetStateV1,
    mirror: &crate::palw_bond_budget_v1::PalwBondBudgetMirrorV1,
    model: &Hash64, selected: u64, now: u64,
) -> Option<Value> {
    let epoch = budget.header.allocation?;
    let policy = mirror.allocation_at(selected)?;
    let end = mirror.next_allocation_boundary(selected)?;
    if !budget.allocation_bootstrapping_v1() || budget.models.contains_key(model)
        || mirror.policy.digest() != budget.header.policy_digest
        || mirror.allocation_epoch_at(selected)? != epoch.index || end.checked_sub(policy.epoch_daa)? != epoch.start_daa
        || now < selected || now >= end
    {
        return None;
    }
    Some(json!({"epoch": epoch.index, "epochStartDaa": epoch.start_daa, "untilExclusive": end, "sumA": epoch.sum_a.to_string()}))
}

fn palw_status_view_unchecked_with_cut_v1(
    state: &PalwChainStateV2,
    params: &PalwStateParamsV2,
    view: PalwStatusViewV1,
    clock: &PalwUserViewClockV1,
    cut: Option<u64>,
    burn_only: bool,
) -> Option<Value> {
    let now = clock.next_daa;
    match view {
        PalwStatusViewV1::ClaimLifecycle(c) => claim_lifecycle_with_cut_v1(state, params, &c, clock, cut),
        PalwStatusViewV1::ExecutorClaimsPage(bond, cursor) => {
            // Bound the scan even if none of the scanned claims belongs to this bond.
            let mut iter = state.claims_after(cursor);
            let mut rows = Vec::new();
            let mut last = None;
            for (id, claim) in iter.by_ref().take(PALW_USER_STATUS_ROWS_V1) {
                last = Some(id);
                if claim.bond != bond {
                    continue;
                }
                let (phase, _, reason) = palw_claim_phase_text_v1(&claim.phase);
                let terminal_deadline = claim.phase.is_terminal().then(|| {
                    crate::palw_producer_v2::palw_claim_phase_deadline_v1(state, id, claim, params, None)
                }).flatten();
                rows.push(json!({
                    "claimId":id, "classId":claim.class_id, "acceptedDaa":claim.accepted_daa,
                    "acceptedBlock":claim.accepted_block, "workLeaves":claim.work_leaves,
                    "freePrompt":matches!(claim.source, crate::palw_state_v2::PalwClaimSourceV2::FreePrompt { .. }),
                    "phase":phase, "voidReason":reason, "reboundDaa":claim.rebound_daa, "terminalDeadlineDaa":terminal_deadline,
                    "certification":cert::palw_claim_certification_status_v1(state, params, id, claim),
                }));
            }
            Some(json!({"tipBlock":state.last_point().map(|p|p.block), "bond":palw_bond_key_text_v1(&bond),
                "claims":rows,"nextAfter":if iter.next().is_some() { last } else { None }}))
        }
        PalwStatusViewV1::ModelTier(c) => palw_model_tier_json_v1(state, params, c.as_ref(), now),
        PalwStatusViewV1::Arming => Some(palw_arming_json_v1(params, now)),
        PalwStatusViewV1::BondBudget(b) => palw_bond_budget_json_v1(state, params, &b, now),
        PalwStatusViewV1::ClaimBudget(c) => palw_claim_budget_json_v1(state, params, &c, now),
        PalwStatusViewV1::ModelAllocation(m) => palw_model_allocation_json_v1(state, params, m.as_ref(), now),
        PalwStatusViewV1::CapitalPreflight(_) => None, // requires network admission rules
        PalwStatusViewV1::CapitalAssignment(b) => palw_capital_assignment_json_v1(state, params, &b, now),
        PalwStatusViewV1::KernelClasses => crate::palw_user_job_views_v1::palw_kernel_classes_json_v1(state, params, clock),
        PalwStatusViewV1::KernelJob(j) => crate::palw_user_job_views_v1::palw_kernel_job_json_v1(state, &j, clock),
        PalwStatusViewV1::KernelResult(j) => crate::palw_user_job_views_v1::palw_kernel_result_json_v1(state, &j, clock),
        PalwStatusViewV1::Moe3MigrationClaimsPage(model, after) => {
            let mut claims = state.claims_after(after);
            let mut rows = Vec::new();
            let mut last = None;
            for (id, claim) in claims.by_ref().take(PALW_USER_STATUS_ROWS_V1) {
                last = Some(id);
                if claim.can_change_legacy_reserve(model) {
                    let (phase, phase_daa, _) = palw_claim_phase_text_v1(&claim.phase);
                    rows.push(json!({"claimId":id,"acceptedBlock":claim.accepted_block,"acceptedDaa":claim.accepted_daa,
                        "phase":phase,"phaseDaa":phase_daa,"escrowedRewardSompi":claim.escrowed_reward}));
                }
            }
            Some(json!({"version":PALW_USER_STATUS_VERSION_V1,"kind":"palwMoe3MigrationClaimsPage",
                "selectedBlock":state.last_point().map(|p| p.block),"model":model,"claims":rows,
                "migrationPending":state.moe3_legacy_market_pending(model),
                "nextAfter":if claims.next().is_some() { last } else { None }}))
        }
        PalwStatusViewV1::Moe3Market(model) => {
            let market = state.moe3_market(model);
            let creator = state.moe3_trade_terms(model, now, cut, burn_only);
            let grant = state.hf_market_fee(model).flatten();
            let payees_admitted = creator.map(|kind| state.moe3_trade_payees_admitted(model, kind, now, cut));
            Some(json!({
                "version": PALW_USER_STATUS_VERSION_V1,
                "kind": "palwMoe3Market",
                "nowDaa": now,
                "selectedBlock": state.last_point().map(|p| p.block),
                "model": model,
                "authorized": state.model_authorized_at_cut(model, now, cut),
                "tradingAuthorized": market.is_some() && payees_admitted == Some(true) && state.model_mining_authorized_at_cut(model, now, cut),
                "tradeFeePayeesAdmitted": payees_admitted,
                "tradeBurnPermille": creator.map(|terms| terms.fees(1_000).burn),
                "developerRecipient": grant.map(|g| g.recipient),
                "developerEvidence": grant.map(|g| g.evidence),
                "tradeDeveloperPermille": grant.map_or(0, |_| 10),
                "tradeCreatorPermille": creator.map(|terms| if grant.is_some() { 0 } else { terms.fees(1_000).registrant }),
                "creator": creator.map(|creator| match creator {
                    crate::palw_model_market_v1::moe3::trade::Creator::Genesis => "genesis",
                    crate::palw_model_market_v1::moe3::trade::Creator::Registered
                    | crate::palw_model_market_v1::moe3::trade::Creator::Developer
                    | crate::palw_model_market_v1::moe3::trade::Creator::LegacyRegistered => "registered",
                }),
                "stopped": state.common_model_stopped(model),
                "wholeMarketMigrationPending": state.moe3_legacy_market_pending(model),
                "wholeMarketMigrated": state.moe3_legacy_market_migrated(model),
                "historicalWholeMarket": state.moe3_legacy_market_history(model),
                "market": market.map(|m| json!({
                    "virtualCash": m.virtual_cash.to_string(),
                    "realCash": m.real_cash.to_string(),
                    "seedFloor": m.seed_floor.to_string(),
                    "inventory": m.inventory.to_string(),
                    "holders": m.holders.to_string(),
                    "retired": m.retired.to_string(),
                    "issued": m.issued.to_string(),
                })),
            }))
        }
        // Handled by the fallible dispatcher before this compatibility projection.
        PalwStatusViewV1::Moe3Wallet(..) | PalwStatusViewV1::Moe3Bond(..) => None,
        PalwStatusViewV1::Moe3LegacyPosition(model, owner) => Some(json!({
            "version": PALW_USER_STATUS_VERSION_V1, "kind": "palwMoe3LegacyPosition",
            "selectedBlock": state.last_point().map(|p| p.block), "model": model, "legacyOwner": owner,
            "claimable": state.moe3_legacy_market_migrated(model), "whole": state.model_position(&model, &owner).to_string(),
        })),
        PalwStatusViewV1::Moe3Award(claim) => {
            let burn = state.moe3_market_burn(claim);
            let funding = state.moe3_issued_funding(claim);
            let receipt = state.moe3_award_receipt(claim);
            let service = funding.as_ref().zip(receipt.as_ref()).filter(|(f, _)| f.expiry_close_slot.is_some())
                .and_then(|(f, r)| crate::palw_state_v2::moe3_award::market_expiry::ServiceDebit::from_native_award(
                    state.kernel_route()?,claim,r,f).ok());
            let minimal=state.moe3_minimal_review_award(claim).ok().flatten();
            Some(json!({
            "version": PALW_USER_STATUS_VERSION_V1, "kind": "palwMoe3Award", "root": state.state_root(),
            "minimalReviewSettlement":minimal.as_ref().map(|r|serde_json::json!({
                "version":2,"offer":r.quote.offer,"payer":r.quote.payer,"feeFinalization":r.quote.fee_finalization,
                "nominalSompi":r.quote.nominal_sompi.to_string(),"actualIssuedSompi":r.quote.issued_sompi.to_string(),
                "panelBudgetSompi":r.quote.panel_budget_sompi.to_string(),"paidServiceSompi":r.quote.paid_service_sompi.to_string(),
                "payerReimbursementSompi":r.quote.reimbursement_sompi.to_string(),"unissuedSompi":r.quote.unissued_sompi.to_string()})),
            "marketReserveFunding": service.zip(receipt.as_ref()).and_then(|(service, receipt)|
                crate::palw_state_v2::moe3_award::market_expiry::ReserveDebit::from_award(service, receipt).ok()
                    .map(|debit| json!({
                        "reserveSompi": debit.reserve_sompi.to_string(),
                        "sourceTransactionId": debit.outpoint.transaction_id, "sourceIndex": debit.outpoint.index,
                        "marketFillBlock": receipt.market_terminal,
                        "applied": state.last_point().zip(receipt.market_terminal).map(|(point, fill)| point.block != fill),
                        "remainder": debit.remainder_output().map(|(out, value)| json!({
                            "transactionId": out.transaction_id, "index": out.index, "sompi": value.to_string()
                        })),
                    }))),
            "serviceFunding": service.filter(|debit| debit.service_sompi > 0).map(|debit| json!({
                "amountSompi": debit.service_sompi.to_string(),
                "awardBlock": receipt.as_ref().map(|r| r.block),
                "applied": state.last_point().zip(receipt.as_ref()).map(|(point, award)| point.block != award.block),
                "sourceTransactionId": debit.outpoint.transaction_id, "sourceIndex": debit.outpoint.index,
                "remainder": debit.market_input().map(|(out, amount)| json!({
                    "transactionId": out.transaction_id, "index": out.index, "sompi": amount.to_string()
                })),
            })),
            "fundingOutput": funding.map(|funding| json!({
                "transactionId": funding.outpoint.transaction_id, "index": funding.outpoint.index,
                "outputSompi": funding.output_value.to_string(), "sourceDaa": funding.source_daa.to_string(),
                "sourcePolicy": if funding.expiry_close_slot.is_some() { "market-expiry-burn-v2" } else { "original-v1" },
                "attempt": faster_hex::hex_string(&funding.attempt),
            })),
            "selectedBlock": state.last_point().map(|p| p.block), "claim": claim,
            "cumulativeMarketBurnSompi": state.moe3_total_market_burn().ok().map(|amount| amount.to_string()),
            "marketBurn": burn.map(|(block, effect)| json!({
                "block": block, "burnedSompi": effect.burned_sompi.to_string(), "deadlineDaa": effect.deadline.to_string(),
                "spentTransactionId": effect.outpoint.transaction_id, "spentIndex": effect.outpoint.index,
                "remainder": effect.remainder_output().map(|(out, amount)| json!({
                    "transactionId": out.transaction_id, "index": out.index, "sompi": amount.to_string()
                })),
            })),
            "receipt": receipt.map(|r| json!({
                "source": r.source, "block": r.block, "model": r.model, "work": r.work,
                "reservation": r.reservation, "miner": crate::palw_user_views_v1::palw_bond_key_text_v1(&r.miner),
                "workConsumed": state.moe3_work_consumed(r.work),
                "execCredit": state.exec_credit_state(r.work, now).map(|stage| {
                    let consumption = state.exec_credit_consumption(r.work);
                    let hold = consumption.as_ref().map(|used| used.reservation.clone())
                        .or_else(|| state.exec_credit_hold(r.work));
                    json!({
                        "state": stage, "evaluatedAtDaa": now.to_string(),
                        "scheduleReservation": hold.map(|h| json!({
                            "id": h.freeze.reservation, "freezeBlock": h.freeze_block, "purpose": h.purpose,
                            "creditSet": h.freeze.credit_set, "round": h.freeze.round.to_string(),
                            "generation": h.freeze.generation.to_string(), "firstSlot": h.freeze.first_slot.to_string(),
                            "endSlotExclusive": h.freeze.end_slot_exclusive.to_string(),
                        })),
                        "consumption": consumption.map(|used| json!({
                            "scheduleId": used.spend.schedule_id, "slot": used.spend.slot.to_string(),
                            "signedAnchor": used.spend.signed_anchor, "signedRound": used.spend.signed_round.to_string(),
                            "permitIndex": used.spend.permit_index, "certificateId": used.certificate_id,
                            "certificateBlock": used.certificate_block, "carrierBlock": used.carrier,
                            "acceptingBlock": used.accepting,
                        })),
                    })
                }),
                "consumedExecSlot": state.moe3_consumed_slot(r.reservation).ok().flatten().map(|(owner, until)| json!({
                    "reservation": r.reservation, "claim": owner, "liabilityUntilDaa": until.to_string()
                })),
                "coinbaseSompi": r.coinbase.to_string(), "purchaseSompi": r.purchase.to_string(),
                "lpSompi": r.lp_cash.to_string(), "panelSompi": r.panel.to_string(),
                "bftSompi": r.bft.to_string(), "bftAuthority": r.bft_authority,
                "serviceDisposition": if r.bft == 0 { "noAllocation" } else if r.bft_paid { "allocatedToPayout" }
                    else if state.last_point().is_some_and(|p| p.daa_score > r.deadline) { "closedHeldAtSource" }
                    else { "heldAtSource" },
                "bftHeldSompi": if r.bft_paid { "0".to_owned() } else { r.bft.to_string() },
                "bftPaid": r.bft_paid, "deadlineDaa": r.deadline, "marketTerminal": r.market_terminal,
                "unallocatedSompi": if burn.is_some() { "0".to_owned() } else { r.unallocated_cash.to_string() }, "grossAtoms": r.gross_atoms.to_string(),
                "lpAtoms": r.lp_atoms.to_string(), "minerAtoms": r.miner_atoms.to_string(),
            })),
            }))
        }
        PalwStatusViewV1::Bmr1Retirement(model) => {
            let retirement = state.bmr1_retirement(model);
            Some(json!({
                "version": PALW_USER_STATUS_VERSION_V1,
                "kind": "palwBmr1Retirement",
                "nowDaa": now,
                "model": model,
                "stopped": state.common_model_stopped(model),
                "retired": retirement.is_some(),
                "retirement": retirement.map(|r| json!({
                    "block": r.block,
                    "daa": r.daa,
                    "caseId": r.ballot.case_id,
                    "burnedSompi": r.burned_misaka_sompi().map(|v| v.to_string()),
                })),
            }))
        }
        PalwStatusViewV1::Mad2Admission(model) => {
            let authority = state.mad2_admission_authority();
            let authority_json = |a: crate::palw_tb1::mad2_authority::AdmissionAuthorityReceipt| json!({
                "block": a.block, "rosterMarker": Hash64::from_bytes(a.marker), "policy": a.policy, "version": a.version,
            });
            let model_info = model.map(|m| {
                let receipt = state.effective_admission_receipt_at_cut(m, now, cut);
                let decision = receipt.map(|(_, decision)| decision);
                let latest = state.latest_admission_status(m, now);
                let pending = latest.as_ref().and_then(|status| state.common_admission_pending(status.anchor, now));
                let opening = |p: crate::palw_tb1::mad2_admission::AdmissionProposal| json!({
                    "artifactRoot": p.artifact_root, "registrationRef": p.registration_ref,
                    "descriptor": p.descriptor, "kernelContract": p.kernel_contract, "generation": p.generation,
                });
                let selected_daa = state.last_point().map(|point| point.daa_score);
                let allocation_policy = params.bond_budget();
                let selected_epoch = selected_daa.and_then(|daa| allocation_policy?.allocation_epoch_at(daa));
                let next_boundary = selected_daa.and_then(|daa| allocation_policy?.next_allocation_boundary(daa));
                let allocation = state.bond_budget().and_then(|budget| {
                    let epoch = budget.header.allocation?;
                    let row = budget.models.get(&m)?;
                    if Some(epoch.index) != selected_epoch || row.epoch != epoch.index
                        || crate::palw_bond_budget_v1::PalwBondBudgetStateV1::is_allocation_aux_row_v1(row)
                    { return None; }
                    let daa = selected_daa?;
                    let policy = allocation_policy?.allocation_at(daa)?;
                    Some(json!({"epoch":row.epoch, "epochStartDaa":epoch.start_daa,
                        "weight":row.weight.to_string(), "availableBlockUnits":budget.model_block_room_v1(policy, &m, daa),
                        "availableSompi":budget.model_available(&m)}))
                });
                json!({
                    "model": m,
                    "authorized": state.model_authorized_at_cut(m, now, cut),
                    "miningAuthorized": state.model_mining_authorized_at_cut(m, now, cut),
                    "marketExists": state.moe3_market(m).is_some(),
                    "marketMigrationPending": state.moe3_legacy_market_pending(m),
                    "marketMigrationWaitingClaim": state.moe3_migration_waiting_claim(m),
                    "registeredTirInventoryRoot": crate::palw_artifact_identity_v1::palw_registered_inventory_root_v1(state, &m).map(|root| root.hash()),
                    "registrationIdentity":state.model_registration_key(m).map(|pk| kaspa_hashes::blake2b_512_address_payload(&pk)),
                    "activeContainerRegistrantBond": crate::palw_tir_container_v1::palw_tir_container_registrant_v1(state, &m)
                        .ok().flatten().map(|(bond, _)| palw_bond_key_text_v1(bond)),
                    "containerBinding": crate::palw_tir_container_v1::palw_tir_bound_container_v1(state, m)
                        .map(|row| json!({"containerRoot": row.container_root, "boundDaa": row.bound_daa})),
                    "selectedEpochAllocation": allocation,
                    "selectedAllocationBootstrap": state.bond_budget().and_then(|budget|
                        selected_allocation_bootstrap(budget, allocation_policy?, &m, selected_daa?, now)),
                    "selectedAllocationEpoch": selected_epoch,
                    "nextAllocationBoundaryDaa": next_boundary,
                    "stopped": state.common_model_stopped(m),
                    "burnPaused": state.model_burn_receipt(m).is_some_and(|receipt| receipt.paused()),
                    "effectiveAdmissionYes": decision.map(|d| d.yes),
                    "effectiveAdmissionAnchor": decision.map(|d| d.anchor),
                    "effectiveAdmissionBlock": receipt.map(|(block, _)| block),
                    "genesisMarket": state.class(&m).is_some_and(|class| state.genesis_market_matches(m, class.artifact_root)),
                    "effectiveAdmissionMarker": decision.map(|d| Hash64::from_bytes(d.marker)),
                    "effectiveAdmissionAuthority": decision.and_then(|d| state.frozen_admission_authority(d.anchor)).map(authority_json),
                    "pendingAdmissionAuthority": latest.as_ref().and_then(|status| state.frozen_admission_authority(status.anchor)).filter(|_| pending.is_some()).map(authority_json),
                    "effectiveAdmissionOpening": decision.map(|d| opening(d.proposal)),
                    "pendingAdmissionOpening": pending.map(opening),
                    "latestProposal": latest.as_ref(),
                    "latestDecision": latest.as_ref().and_then(|status| {
                        let block = status.decision_block?;
                        let vote = state.common_admission_decision(block)?;
                        Some(json!({"block":block, "anchor":vote.anchor, "yes":vote.yes,
                            "marker":Hash64::from_bytes(vote.marker), "opening":opening(vote.proposal),
                            "authority":state.frozen_admission_authority(vote.anchor).map(authority_json)}))
                    }),
                    "latestEvidenceUntilExclusive": latest.as_ref().and_then(|status| state.model_evidence_deadline(status.anchor)),
                    "latestProposalConflictingQuorums": latest.as_ref().and_then(|p| p.opposing_quorums).map(|(yes, no)| json!({"yesBlock":yes,"noBlock":no})),
                })
            });
            Some(json!({
                "version": PALW_USER_STATUS_VERSION_V1,
                "kind": "palwMad2Admission",
                "nowDaa": now,
                "selectedBlock": state.last_point().map(|point| point.block),
                "selectedDaa": state.last_point().map(|point| point.daa_score),
                "authorityEnrolled": authority.is_some(),
                "authority": authority.map(authority_json),
                "model": model_info,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mad2_empty_epoch_requires_current_selected_allocation_and_no_roll() {
        use crate::palw_bond_budget_v1::{
            PalwAllocationEpochV1, PalwAllocationWeightV1, PalwBondBudgetMirrorV1, PalwBondBudgetStateV1,
            PalwModelAllocationPolicyV1,
        };
        let mirror = PalwBondBudgetMirrorV1 {
            from_daa: 11, policy: crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1(),
            allocation: Some((11, PalwModelAllocationPolicyV1::equal_weight_v4())),
        };
        let mut book = PalwBondBudgetStateV1::new(11, &mirror.policy);
        let id = Hash64::from_u64_word(1);
        assert!(selected_allocation_bootstrap(&book, &mirror, &id, 16, 17).is_none());
        book.header.allocation = Some(PalwAllocationEpochV1 {
            index: 0, start_daa: 11, sum_a: PalwAllocationWeightV1::ZERO, accrued_sompi: 0,
        });
        assert_eq!(selected_allocation_bootstrap(&book, &mirror, &id, 16, 17),
                   Some(json!({"epoch":0,"epochStartDaa":11,"untilExclusive":731,"sumA":"0"})));
        for (selected, now) in [(10, 11), (16, 15), (730, 731), (731, 732)] {
            assert!(selected_allocation_bootstrap(&book, &mirror, &id, selected, now).is_none());
        }
        book.header.allocation.as_mut().unwrap().sum_a = PalwAllocationWeightV1::from(1u64);
        assert!(selected_allocation_bootstrap(&book, &mirror, &id, 16, 17).is_none());
    }

    #[test]
    fn first_exec_allocation_view_preserves_unweighted_listings_and_the_original_boundary() {
        use crate::palw_bond_budget_v1::{
            PalwAllocationEpochV1, PalwAllocationWeightV1, PalwBondBudgetMirrorV1, PalwBondBudgetStateV1,
            first_exec, palw_model_bond_allocation_estimate_v1,
        };
        use crate::palw_state_v2::{PalwBlockContextV2, PalwStateCarriageV2};

        let id = Hash64::from_u64_word(10);
        let other = Hash64::from_u64_word(11);
        let mirror = PalwBondBudgetMirrorV1 {
            from_daa: 18_400,
            policy: crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1(),
            allocation: Some((18_400, palw_model_bond_allocation_estimate_v1())),
        };
        let mut book = PalwBondBudgetStateV1::new(18_400, &mirror.policy);
        book.header.allocation = Some(PalwAllocationEpochV1 {
            index: 21, start_daa: 33_523, sum_a: PalwAllocationWeightV1::ZERO, accrued_sompi: 0,
        });
        first_exec::prefunded_listing_for_test(&mut book, id, 5);
        first_exec::on_opening(&mut book, other, 0, &mut vec![]).unwrap();
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_u64_word(1), 4, 1000, 100, 1000, 0)
            .unwrap().with_bond_budget(Some(mirror));
        let mut carriage = PalwStateCarriageV2::from_state(&PalwChainStateV2::genesis());
        carriage.last_point = Some(PalwBlockContextV2 { block: Hash64::from_u64_word(99), daa_score: 34_239, blue_score: 99, subsidy: 0 });
        carriage.bond_budget = Some(book);
        let state = carriage.into_state(&params, None).unwrap();
        let read = |target, daa| palw_model_allocation_json_v1(&state, &params, target, daa).unwrap();
        assert!(palw_model_allocation_json_v1(&state, &params, Some(&id), 33_522).is_none());
        assert!(palw_model_allocation_json_v1(&state, &params, Some(&id), 33_523).is_some());
        let all = read(None, 34_239);
        assert_eq!(all["modelCount"], 0);
        assert_eq!(all["firstExecPool"]["count"], 2);
        let selected = read(Some(&id), 34_239);
        assert_eq!(selected["models"], json!([]));
        assert_eq!(selected["truncated"], false);
        assert_eq!(selected["nextAllocationEpochDaa"], 34_240);
        assert_eq!(selected["firstExecPool"]["models"][0]["model"], id.to_string());
        // Financial history alone cannot supply the missing admission or Ready.
        let item = &selected["firstExecPool"]["models"][0];
        assert_eq!(item["fundedSompi"], 5);
        assert_eq!(item["miningAuthorized"], false);
        assert!(item["jointReady"].is_null());
        assert_eq!(item["budgetReady"], false);
        assert_eq!(read(Some(&other), 34_239)["firstExecPool"]["models"][0]["budgetReady"], false);
        let pending = read(Some(&id), 34_240);
        assert_eq!(pending["allocationRollPending"], true);
        assert_eq!(pending["nextAllocationEpochDaa"], 34_240);
        assert_eq!(pending["firstExecPool"]["models"][0]["budgetReady"], false);
    }

    #[test]
    fn void_codes_match_the_rpc_spelling() {
        assert_eq!(void_code("PanelDaDisclosureDefault"), "panel_da_disclosure_default");
        assert_eq!(void_code("CourtFraud"), "court_fraud");
        assert!(palw_status_code_text_v1("panel_da_disclosure_default").is_some());
        assert!(palw_status_code_text_v1(crate::palw_g14_gates_v1::PALW_G14_ROUTE_ABSENT_CODE_V1).is_some());
        assert!(palw_status_code_text_v1(crate::palw_g14_gates_v1::PALW_G14_JOB_UNJUDGEABLE_CODE_V1).is_some());
    }

    #[test]
    fn arming_reads_without_any_fence() {
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_bytes([1; 64]), 4, 1000, 100, 1000, 0).unwrap();
        let doc = palw_arming_json_v1(&params, 10);
        assert!(doc["gateC"].is_null() && doc["g14RouteRequired"].is_null(), "no fence: nothing armed");
        assert_eq!(doc["kind"], "palwArming");
        assert_eq!(doc["routeFamilies"].as_array().unwrap().len(), G14_FAMILIES.len() + 1);
        let model_one = doc["routeFamilies"].as_array().unwrap().last().unwrap();
        assert_eq!(model_one["family"], "g14ModelPanelOne");
        assert_eq!(model_one["armed"], false);
        assert_eq!(model_one["seatCount"], 1);
        assert_eq!(model_one["modelReviewRequired"], false);
    }
}
