//! Read-only comparison of the unadopted RC3 common-definition frames.
//! This is NOT the RFC 0006 §9.2 generation/{suite,EXEC}/v1 experiment.
//! No policy bytes or signing inputs are exported. A match confers no
//! authority and must never select a contract, change admission, or arm a cut.
//!
//! Inputs: the frozen 95fd3b44 review grammar and the independent Python /
//! Node vectors. Neither the call site nor an override can supply definitions,
//! a suite reference, or replacement predecessor fingerprints.

use crate::{
    Hash, Hash64,
    config::params::Params,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_rebootstrap::authorized_ruleset,
        common_role::CommonRoleTerms,
        exec_close_carrier::ExecCloseCarrier,
        panel_reply_carrier::replay_policy_id,
        rebootstrap::{RecoveryPlan, RecoveryPurpose},
    },
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sha3::Sha3_512;
use std::io;

const REVIEW: &[u8] = include_bytes!("g1_policy_review/review-canonical.json");
const VECTORS: &[u8] = include_bytes!("g1_policy_review/proposed-vectors.json");
const REVIEW_PIN: &str = "25ada7878f1e383d67974844c86aa519af2dce916d0039f6321217256ba0203d";
const VECTOR_PIN: &str = "1f0546ea3ee837484ee745fb1e48fa7d8db5608617f03f77310cc88b319d8925";
const SCOPE: &str = "Testnet12/RC3/new-common-recovery-and-same-lineage-successors";
const SUITE_DOMAIN: &[u8] = b"MISAKA/TB1/testnet12/common-definitions/suite/v1\0";
const EXEC_DOMAIN: &[u8] = b"MISAKA/TB1/testnet12/common-definitions/EXEC/v1\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub enum Comparison {
    UnadoptedMatch,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unadopted RC3 policy comparison mismatch")
}

fn pinned(raw: &[u8], pin: &str) -> io::Result<Value> {
    if faster_hex::hex_string(&Sha256::digest(raw)) != pin {
        return Err(invalid());
    }
    Ok(serde_json::from_slice(raw)?)
}

#[derive(Clone, Copy)]
struct Context {
    genesis: Hash64,
    params: Hash,
    schedule: Hash,
    recovery: Hash,
    capacity: Hash64,
}

impl Context {
    fn native(rc3: &Params) -> io::Result<Self> {
        // Use the actual, fully configured predecessor. The dormant shipped
        // defaults, a prospective generation profile and paid devnets differ.
        if !rc3.is_palw_testnet12_genesis() || rc3.palw_tb1_generation.is_some() {
            return Err(invalid());
        }
        let recovery = authorized_ruleset(rc3).ok_or_else(invalid)?;
        let capacity = rc3.palw_tb1_stage_capacity_policy().ok_or_else(invalid)?.id();
        Ok(Self {
            genesis: rc3.genesis.hash,
            params: rc3.consensus_params_id(),
            schedule: rc3.consensus_schedule_id(),
            recovery,
            capacity,
        })
    }
}

// The only JSON inputs are SHA256-pinned bytes, fixed strings, native
// unsigned integers and lowercase hex. Sort nested keys even when Cargo
// feature unification enables serde_json/preserve_order. Never sort arrays.
fn frame(domain: &[u8], mut fields: Value) -> io::Result<Vec<u8>> {
    fields.sort_all_objects();
    let bytes = serde_json::to_vec(&fields)?;
    let len = u16::try_from(bytes.len()).map_err(|_| invalid())?;
    if len == 0 || !bytes.is_ascii() {
        return Err(invalid());
    }
    Ok([domain, &1u16.to_le_bytes(), &u32::from(len).to_le_bytes(), &bytes].concat())
}

struct Pair {
    suite: Vec<u8>,
    exec: Vec<u8>,
}

fn id(frame: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::digest(frame).into())
}

fn compare_vector(bytes: &[u8], vector: &Value) -> io::Result<()> {
    if vector["length"].as_u64() != Some(bytes.len() as u64)
        || vector["sha256"] != faster_hex::hex_string(&Sha256::digest(bytes))
        || vector["sha3_512"] != id(bytes).to_string()
    {
        return Err(invalid());
    }
    Ok(())
}

fn derive(c: Context) -> io::Result<Pair> {
    let doc = pinned(REVIEW, REVIEW_PIN)?;
    let expected = pinned(VECTORS, VECTOR_PIN)?;
    let context = json!({
        "network": "testnet-12", "genesis": c.genesis.to_string(),
        "commonRecoveryRuleset": c.recovery.to_string(), "stageCapacityPolicy": c.capacity.to_string(),
    });
    let predecessor = json!({
        "genesis": c.genesis.to_string(), "params": c.params.to_string(), "schedule": c.schedule.to_string(),
    });
    if doc["review"] != "UNADOPTED_REVIEW_ONLY"
        || expected["status"] != "UNADOPTED_CONFORMANCE_ONLY"
        || expected["reviewSha256"] != REVIEW_PIN
        || expected["reviewedSource"] != doc["sourceCommit"]
        || expected["scope"] != SCOPE
        || expected["predecessor"] != predecessor
        || doc["historicalContext"] != context
        || [
            "policyAdopted",
            "activationAllowed",
            "signingAuthorized",
            "submissionAuthorized",
            "nativeAdmissionConfirmed",
        ]
        .iter()
        .any(|k| expected[*k].as_bool() != Some(false))
    {
        return Err(invalid());
    }
    let imp = &doc["implementation95fd"];
    let mut requirements = doc["requirements"]["suite"].clone();
    requirements["authentication"]["verificationBytes"] = json!(MLDSA87_PUBKEY_LEN);
    requirements["authentication"]["signatureBytes"] = json!(MLDSA87_SIGNATURE_LEN);
    let mut plan = imp["plan"].clone();
    plan["roundOrder"] = json!(RecoveryPurpose::ORDERED.map(RecoveryPurpose::name));
    plan["panelReplayPolicy"] = json!(replay_policy_id(1).to_string());
    if requirements != doc["requirements"]["suite"] || plan != imp["plan"] {
        return Err(invalid());
    }
    let common = json!({
        "context": context, "scope": SCOPE, "predecessorParams": c.params.to_string(),
        "predecessorSchedule": c.schedule.to_string(),
    });
    let mut suite_fields = common.clone();
    suite_fields["requirements"] = requirements;
    suite_fields["channel"] = imp["channel"].clone();
    let suite = frame(SUITE_DOMAIN, suite_fields)?;
    // The EXEC frame references the entire newly encoded suite frame, not
    // the vector's digest field, its JSON body, or a caller-supplied ID.
    let mut exec_fields = common;
    exec_fields["requirements"] = doc["requirements"]["execution"].clone();
    exec_fields["suiteReference"] = json!(id(&suite).to_string());
    exec_fields["registration"] = imp["registration"].clone();
    exec_fields["plan"] = plan;
    let exec = frame(EXEC_DOMAIN, exec_fields)?;
    compare_vector(&suite, &expected["vectors"]["suite"])?;
    compare_vector(&exec, &expected["vectors"]["EXEC"])?;
    Ok(Pair { suite, exec })
}

/// Conformance of a loaded RC3 predecessor against both independent vectors.
pub fn compare_rc3(rc3: &Params) -> io::Result<Comparison> {
    derive(Context::native(rc3)?)?;
    Ok(Comparison::UnadoptedMatch)
}

/// Require byte-for-byte canonical frames in suite, EXEC order.
/// Caller bytes are neither deserialized nor hashed.
pub fn compare_frames(rc3: &Params, suite: &[u8], exec: &[u8]) -> io::Result<Comparison> {
    derive(Context::native(rc3)?)?.compare_frames(suite, exec)
}

impl Pair {
    fn compare_frames(&self, suite: &[u8], exec: &[u8]) -> io::Result<Comparison> {
        if self.suite != suite || self.exec != exec {
            return Err(invalid());
        }
        Ok(Comparison::UnadoptedMatch)
    }

    fn compare_plan(&self, plan: &RecoveryPlan, role: &CommonRoleTerms) -> io::Result<Comparison> {
        plan.commitments().map_err(|_| invalid())?;
        if plan.suite != id(&self.suite)
            || role.next_suite != plan.suite
            || plan.rounds[0].freeze_policy != id(&self.exec)
            || plan.rounds[1].freeze_policy != replay_policy_id(1)
            || plan.rounds[2].freeze_policy != role.policy_root()
            || borsh::to_vec(plan)?.len() != 512
            || borsh::to_vec(role)?.len() != 164
        {
            return Err(invalid());
        }
        Ok(Comparison::UnadoptedMatch)
    }
}

/// Producer-side comparison only. Pass the ROLE terms opening the plan's
/// third freeze, not the recovery duty summary or an arbitrary successor.
pub fn compare_plan(rc3: &Params, plan: &RecoveryPlan, role: &CommonRoleTerms) -> io::Result<Comparison> {
    derive(Context::native(rc3)?)?.compare_plan(plan, role)
}

/// Consumer-side comparison for one proposed registration and the actual
/// common PREPARED pair. Does not validate signatures, inclusion, other
/// slots, deadline, or consumer set. Normal admission remains mandatory.
pub fn compare_prepared_slot(
    rc3: &Params,
    parent: &PalwChainStateV2,
    carrier: &ExecCloseCarrier<'_>,
    slot: u64,
    role: &CommonRoleTerms,
) -> io::Result<Comparison> {
    let context = Context::native(rc3)?;
    let pair = derive(context)?;
    let tip = parent.last_point().ok_or_else(invalid)?.block;
    let epoch = parent.tb1_common_prepared_epoch(carrier.preparation)?.ok_or_else(invalid)?;
    let rounds = parent.tb1_prepared_mining_pair(carrier.preparation, tip)?.ok_or_else(invalid)?;
    let (_, row) = carrier.proposed_registration(slot).map_err(|_| invalid())?;
    if epoch.capacity_policy != Some(context.capacity)
        || epoch.authority_id.is_none()
        || carrier.qualified_rounds.as_bytes() != rounds.commitment()
        || carrier.closure.round.id() != rounds.exec().id()
        || carrier.closure.qual_root != rounds.exec_qual()
        || row.preparation != carrier.preparation
        || row.qualified_rounds != carrier.qualified_rounds
        || row.policy != epoch.plan.rounds[0].freeze_policy
        || row.policy.as_bytes() != carrier.closure.policy_root
    {
        return Err(invalid());
    }
    pair.compare_plan(&epoch.plan, role)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::{ForkActivation, TESTNET_PARAMS, palw_t12_shipped_params},
        palw_tb1::rebootstrap::RecoveryRound,
    };

    // Original RC3 predecessor IDs from scripts/ops/testnet12_first_lead_history.py.
    // Only the historic three common-duty cuts are populated here to derive
    // the original ruleset and policy, not a complete live RC3 configuration.
    fn historical() -> Context {
        let mut p = palw_t12_shipped_params();
        let cut = Some(ForkActivation::new(24_618));
        p.palw_t12_initial_recovery_v1 = cut;
        p.palw_current_protocol_v1 = cut;
        p.palw_tb1_common_roles_v1 = cut;
        Context {
            genesis: p.genesis.hash,
            params: "16c4e75434e577f7668aea6c1a14b3e974b1c02d523a34d5728c12c2567afa5c".parse().unwrap(),
            schedule: "dc53cf7b750edc2a8a871fd59fdc00bfd572d06a567f5b3a72e6e9ef1d264bcd".parse().unwrap(),
            recovery: authorized_ruleset(&p).unwrap(),
            capacity: p.palw_tb1_stage_capacity_policy().unwrap().id(),
        }
    }

    #[test]
    fn native_definitions_match_both_independent_vectors() {
        let p = derive(historical()).unwrap();
        for (frame, domain, expected_len) in [(&p.suite, SUITE_DOMAIN, 1762), (&p.exec, EXEC_DOMAIN, 1886)] {
            assert_eq!(frame.len(), expected_len);
            let rest = frame.strip_prefix(domain).unwrap();
            assert_eq!(&rest[..2], &1u16.to_le_bytes());
            assert_eq!(&rest[2..6], &((rest.len() - 6) as u32).to_le_bytes());
            assert_eq!(rest.last(), Some(&b'}'));
        }
        let exec: Value = serde_json::from_slice(&p.exec[EXEC_DOMAIN.len() + 6..]).unwrap();
        assert_eq!(exec["suiteReference"], id(&p.suite).to_string());
        assert_ne!(id(&p.suite), id(&p.exec));
        assert_eq!(p.compare_frames(&p.suite, &p.exec).unwrap(), Comparison::UnadoptedMatch);
    }

    #[test]
    fn reject_dormant_or_mixed_context_and_changed_definition_sources() {
        assert!(compare_rc3(&TESTNET_PARAMS).is_err());
        assert!(compare_rc3(&palw_t12_shipped_params()).is_err());
        let c = historical();
        for other in [
            Context {
                genesis: Hash64::default(),
                ..c
            },
            Context { params: c.schedule, ..c },
            Context { schedule: c.params, ..c },
            Context { recovery: c.params, ..c },
            Context { capacity: c.genesis, ..c },
        ] {
            assert!(derive(other).is_err());
        }
        for (raw, pin) in [(REVIEW, REVIEW_PIN), (VECTORS, VECTOR_PIN)] {
            let mut changed = raw.to_vec();
            changed.push(b' ');
            assert!(pinned(&changed, pin).is_err());
        }
    }

    #[test]
    fn reject_crossed_frames_wrong_lengths_and_replaced_suite_reference() {
        let p = derive(historical()).unwrap();
        assert!(p.compare_frames(&p.exec, &p.suite).is_err());
        assert!(p.compare_frames(&p.suite, &p.suite).is_err());
        assert!(p.compare_frames(&p.suite[..p.suite.len() - 1], &p.exec).is_err());
        for offset in [
            0,
            SUITE_DOMAIN.len() - 1,
            SUITE_DOMAIN.len(),
            SUITE_DOMAIN.len() + 2,
            p.suite.len() - 1,
        ] {
            let mut changed = p.suite.clone();
            changed[offset] ^= 1;
            assert!(p.compare_frames(&changed, &p.exec).is_err());
        }
        let mut changed: Value = serde_json::from_slice(&p.exec[EXEC_DOMAIN.len() + 6..]).unwrap();
        changed["suiteReference"] = json!(id(&p.exec).to_string());
        let wrong = frame(EXEC_DOMAIN, changed).unwrap();
        assert_eq!(wrong.len(), p.exec.len());
        assert!(p.compare_frames(&p.suite, &wrong).is_err());
    }

    #[test]
    fn comparison_binds_all_three_purposes_and_actual_role_terms() {
        let pair = derive(historical()).unwrap();
        let role = CommonRoleTerms {
            next_suite: id(&pair.suite),
            next_schedule: Hash64::from_u64_word(9),
            service_from_daa: 1,
            service_until_exclusive: 40,
            evidence_until_exclusive: 50,
            exposure_sompi: 1,
            max_candidates: 4,
        };
        // Unsigned synthetic shape only, no holder identities, keys, funding or activation.
        let round = |close, release, policy| RecoveryRound {
            vss_and_freeze_blue: [1, 2, 3, 4, 5, close],
            release_from_daa: release,
            deadline_exclusive_daa: 30,
            freeze_policy: policy,
        };
        let plan = RecoveryPlan {
            suite: role.next_suite,
            roster: Hash64::from_u64_word(7),
            rounds: [
                round(8, 10, id(&pair.exec)),
                round(10, 12, replay_policy_id(1)),
                round(12, 14, role.policy_root()),
            ],
        };
        assert_eq!(pair.compare_plan(&plan, &role).unwrap(), Comparison::UnadoptedMatch);
        for i in 0..3 {
            let mut bad = plan.clone();
            bad.rounds[i].freeze_policy = plan.suite;
            assert!(pair.compare_plan(&bad, &role).is_err());
        }
        let mut bad = plan.clone();
        bad.suite = id(&pair.exec);
        assert!(pair.compare_plan(&bad, &role).is_err());
        let changed = CommonRoleTerms { exposure_sompi: 2, ..role };
        assert!(pair.compare_plan(&plan, &changed).is_err());
    }
}
