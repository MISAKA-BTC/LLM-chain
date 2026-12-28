//! A target profile alone must never reauthorize an incumbent holder.
use super::*;
use crate::palw_tb1_holder::successor_exchange::duty_keys::{Worker, tests::ordinary_terms};
use kaspa_consensus_core::{
    config::params::{OverrideParams, Params, palw_t12_shipped_params},
    palw_tb1::{common_role::handover::generation::Rules, panel_policy::t12_roles::Fence},
};
use misaka_palw_remote::tb1_exposure::resident_authority::{
    duty_keys::{DUTY_KEY_OWNER_DOMAIN, DUTY_KEY_POLICY_FILE, DUTY_KEY_WORKER_DOMAIN, SignedDutyKeyPolicyV1},
    g14_transition::{Checkpoint, DOMAINS, FILE, Part, Request, Supplement},
};
use std::fs;

fn profiles(at: u64) -> (Params, Params) {
    let mut profile: OverrideParams = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../consensus/core/src/palw_tb1/common_rebootstrap/g1/rc3.json"
    )))
    .unwrap();
    let mut edge: Rules = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../consensus/core/src/palw_tb1/common_rebootstrap/g1/edge316.json"
    )))
    .unwrap();
    edge.activation_daa = 36_205;
    profile.palw_tb1_generation = Some(edge);
    let base = palw_t12_shipped_params();
    let old = base.clone().override_params(profile.clone()).unwrap();
    profile.palw_t12_g14_roles = Some(Fence {
        genesis: old.genesis.hash,
        prior_params: old.consensus_params_id(),
        prior_schedule: old.consensus_schedule_id(),
        activation_daa: at,
        policy: "3f689f468648426cd875acad617513fd4afdcaf5b9d1a906846bfdd7bcd5737ac24e82dc644e25887c0e77cda5e953a33d49e8f4a56d196c58dc510d49178bfc".parse().unwrap(),
    });
    (old, base.override_params(profile).unwrap())
}

fn sign(seed: u8, msg: &[u8], domain: &[u8]) -> (String, String) {
    let pair = ml_dsa_87::generate_key_pair([seed; 32]);
    let sig = ml_dsa_87::sign(&pair.signing_key, msg, domain, [0; 32]).unwrap();
    (hex(pair.verification_key.as_slice()), hex(sig.as_ref()))
}

fn duty(old: &Params) -> SignedDutyKeyPolicyV1 {
    let mut terms = ordinary_terms();
    terms.consensus_params = old.consensus_params_id();
    terms.consensus_schedule = old.consensus_schedule_id();
    terms.not_before_daa = 36_220;
    terms.expires_daa = 38_432;
    terms.drain_until_daa = 38_576;
    terms.maximum_service_until_daa = 39_000;
    terms.maximum_evidence_until_daa = 40_000;
    let message = borsh::to_vec(&terms).unwrap();
    let (owner_key_hex, owner_signature_hex) = sign(41, &message, DUTY_KEY_OWNER_DOMAIN);
    let (worker_key_hex, worker_signature_hex) = sign(42, &message, DUTY_KEY_WORKER_DOMAIN);
    SignedDutyKeyPolicyV1 { terms, owner_key_hex, owner_signature_hex, worker_key_hex, worker_signature_hex }
}

#[test]
fn g14_cut_preserves_the_incumbent_and_charged_prefix_across_restart() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let (old, new) = profiles(36_500); // synthetic cut, no public activation
    let signed = duty(&old);
    let id = signed.terms.id().unwrap();
    fs::write(root.join(DUTY_KEY_POLICY_FILE), serde_json::to_vec(&signed).unwrap()).unwrap();
    assert_eq!(Worker::open(root, &old).unwrap().unwrap().id(), id);
    assert!(Worker::open(root, &new).is_err());
    let (_, payer, mut terms) = fixture();
    terms.consensus_params = old.consensus_params_id();
    terms.consensus_schedule = old.consensus_schedule_id();
    terms.not_before_daa = signed.terms.not_before_daa;
    terms.expires_daa = signed.terms.expires_daa;
    terms.drain_until_daa = signed.terms.drain_until_daa;
    save(root, &payer, &terms);
    let open = || Policy::open(root, terms.genesis, terms.fee_plan, &payer.verification_key).unwrap().unwrap();
    let mut fees = open();
    let mut first = record(1);
    first.admitted_daa = 36_225;
    fees.reserve(root, &Config::new(old.clone()), first.clone()).unwrap();
    let path = root.join(format!("autonomous-reservation-{}-0", fees.id));
    let bytes = fs::read(&path).unwrap();
    let checkpoint = Checkpoint { bindings: 0, actions: 1, prefix: Checkpoint::digest(&[(0, digest(&bytes))]).unwrap() };
    let operation: SignedPolicy =
        serde_json::from_slice(&fs::read(root.join("autonomous-operation-policy-v1.json")).unwrap()).unwrap();
    let req = Request::new(&new, &signed, &operation, checkpoint).unwrap();
    let parts = std::array::from_fn(|i| Part {
        transition: req.id().unwrap(),
        index: i as u8,
        signature_hex: sign([41, 42, 68][i], &req.message().unwrap(), DOMAINS[i]).1,
    });
    let mut cert = Supplement { operation, parts, checkpoint };
    assert!(cert.verify(&old, &signed).is_err());
    assert!(cert.verify(&profiles(36_501).1, &signed).is_err());
    cert.parts.swap(0, 1);
    assert!(cert.verify(&new, &signed).is_err());
    cert.parts.swap(0, 1);
    cert.operation.terms.maximum_actions += 1;
    assert!(cert.verify(&new, &signed).is_err());
    cert.operation.terms.maximum_actions -= 1;
    cert.checkpoint.actions = 0;
    assert!(cert.verify(&new, &signed).is_err());
    cert.checkpoint = checkpoint;
    fs::write(root.join(FILE), serde_json::to_vec(&cert).unwrap()).unwrap();
    let worker = Worker::open(root, &new).unwrap().unwrap();
    assert_eq!(worker.id(), id);
    let scope = worker.transition.unwrap();
    assert_eq!(scope.operation(), fees.id);
    assert!(open().check_configured(&new).is_err());
    fs::remove_file(&path).unwrap();
    assert!(open().bind_transition(root, &new, scope, id).is_err());
    let mut tampered = first.clone();
    tampered.selected_tip = Hash64::from_u64_word(22);
    fs::write(&path, borsh::to_vec(&tampered).unwrap()).unwrap();
    assert!(open().bind_transition(root, &new, scope, id).is_err());
    fs::write(&path, &bytes).unwrap();
    let mut restored = open();
    restored.bind_transition(root, &new, scope, id).unwrap();
    assert!(restored.check_configured(&old).is_err());
    let config = Config::new(new);
    restored.reserve(root, &config, first.clone()).unwrap();
    assert_eq!(restored.reserved_fees, first.fee_sompi);
    let mut second = record(2);
    second.admitted_daa = 36_501;
    second.fee_sompi = 50;
    let mut double = second.clone();
    double.sources = first.sources;
    assert!(restored.reserve(root, &config, double).is_err());
    restored.reserve(root, &config, second).unwrap();
    let mut again = open();
    again.bind_transition(root, &config.params, scope, id).unwrap();
    assert_eq!(again.reserved_fees, terms.maximum_total_fees_sompi);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}
