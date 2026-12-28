//! One T12 payee, two custodians. Both processes check the selected EXEC
//! independently. Only the existing dual-signature TB1PAY01 goes on chain.
use super::{Authority, CliError, Hash64, PalwBondKeyV2, Request, actor_id, error, panel_payee, signing_journal};
use kaspa_consensus_core::{Hash, config::params::Params};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use misaka_cli::paid_hex64::{randomness, seed};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Partner {
    pub program: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Actor,
    Owner,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scope {
    role: Role,
    actor: Hash64,
    payout: Hash64,
    params: Hash,
    schedule: Hash,
}

impl Scope {
    fn key<'a>(&self, local: &'a Authority) -> Result<&'a Path, CliError> {
        match (self.role, local.actor_seed.as_deref(), local.bond_seed.as_deref()) {
            (Role::Actor, Some(path), None) | (Role::Owner, None, Some(path)) => Ok(path),
            _ => Err(error("split PANEL authority requires exactly the local role key")),
        }
    }

    fn check(&self, params: &Params, policy: Hash64, request: &Request, payout: Hash64) -> Result<(), CliError> {
        if !params.palw_t12_g14_roles.is_some_and(|stage| {
            stage.genesis == request.genesis && stage.activation_daa <= request.candidate_daa && stage.policy == policy
        }) || params.consensus_params_id() != self.params
            || params.consensus_schedule_id() != self.schedule
            || request.actor != self.actor
            || payout != self.payout
        {
            return Err(error("split PANEL direction differs from the active T12 profile or authorized destination"));
        }
        Ok(())
    }
}

// The authority has exactly one durable request. A missing reply after an
// intent, or a change of parent, must not cause a second signing attempt.
fn retain(
    path: &Path,
    binding: Hash64,
    request: &Request,
    sign: impl FnOnce() -> Result<Vec<u8>, CliError>,
) -> Result<Vec<u8>, CliError> {
    use signing_journal::{Journal, Step};
    let journal = Journal::open(path, binding)?;
    match journal.begin("split-reply", request, 64 << 10)? {
        Step::Saved(bytes) => Ok(bytes),
        Step::Fresh(pending) => {
            let bytes = sign()?;
            pending.complete(&bytes)?;
            Ok(bytes)
        }
    }
}

pub(super) async fn consent(
    node: &crate::wallet::NodeView,
    authority: &Path,
    authority_bytes: &[u8],
    local: &Authority,
    scope: &Scope,
    policy: Hash64,
    request: &Request,
    owner: &[u8],
    payout: Hash64,
    digest: &[u8; 64],
) -> Result<Vec<u8>, CliError> {
    if local.assignment != super::super::assignment::Assignment::Exact(request.assignment) {
        return Err(error("split PANEL requires the exact selected assignment"));
    }
    scope.check(&node.params, policy, request, payout)?;
    let key = ml_dsa_87::generate_key_pair(seed(scope.key(local)?).map_err(error)?);
    let public = &key.verification_key;
    let actor = scope.role == Role::Actor;
    if (actor && actor_id(public) != request.actor) || (!actor && public.as_slice() != owner) {
        return Err(error("wrong split PANEL signing key"));
    }
    let binding = signing_journal::digest(&("T12/TB1PAY01/split/v1", scope, request, Hash64::from_bytes(*digest)))?;
    let dir = authority.with_extension("split-reply");
    super::check_target(node, authority, authority_bytes, request.parent).await?;
    let bytes = retain(&dir, binding, request, || {
        let sig = ml_dsa_87::sign(&key.signing_key, digest, panel_payee::DOMAIN, randomness().map_err(error)?)
            .map_err(|_| error("PANEL payee signature failed"))?;
        Ok([
            signing_journal::digest(request)?.as_byte_slice().as_slice(),
            if actor { &public.as_slice()[..] } else { &[] },
            sig.as_slice(),
        ]
        .concat())
    })?;
    let signature = extract(&bytes, signing_journal::digest(request)?, actor.then_some(public))?;
    ml_dsa_87::portable::verify(public, digest, panel_payee::DOMAIN, &signature)
        .map_err(|_| error("invalid retained PANEL consent"))?;
    Ok(bytes)
}

fn extract(bytes: &[u8], pin: Hash64, actor: Option<&MLDSA87VerificationKey>) -> Result<MLDSA87Signature, CliError> {
    let bytes = bytes.strip_prefix(pin.as_byte_slice().as_slice()).ok_or_else(|| error("different PANEL request"))?;
    let sig = match actor {
        Some(public) => bytes.strip_prefix(&public.as_slice()[..]).ok_or_else(|| error("different PANEL actor"))?,
        None => bytes,
    };
    Ok(MLDSA87Signature::new(sig.try_into().map_err(|_| error("invalid PANEL fragment length"))?))
}

// The caller checks the combined packet with consensus verify_payloads
// against the selected ledger before signing any of the carrier fees.
pub(super) fn assemble(request: &Request, payout: Hash64, actor: &[u8], owner: &[u8]) -> Result<Vec<u8>, CliError> {
    let pin = signing_journal::digest(request)?;
    let (raw, _) = actor
        .strip_prefix(pin.as_byte_slice().as_slice())
        .and_then(|v| v.split_first_chunk())
        .ok_or_else(|| error("missing PANEL actor response"))?;
    let public = MLDSA87VerificationKey::new(*raw);
    if actor_id(&public) != request.actor {
        return Err(error("PANEL response came from a different actor"));
    }
    Ok(panel_payee::payload(
        &public,
        PalwBondKeyV2(request.bond),
        payout,
        &extract(actor, pin, Some(&public))?,
        &extract(owner, pin, None)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{config::params::palw_t12_shipped_params, tx::TransactionOutpoint};
    use serde_json::json;

    fn request() -> Request {
        Request {
            genesis: palw_t12_shipped_params().genesis.hash,
            assignment: Hash64::from_u64_word(1),
            preparation: Hash64::from_u64_word(2),
            parent: Hash64::from_u64_word(3),
            candidate_blue: Some(10),
            candidate_daa: 5,
            closure: vec![2, 4, 6],
            actor: Hash64::from_u64_word(7),
            bond: TransactionOutpoint::new(Hash64::from_u64_word(8), 1),
        }
    }

    #[test]
    fn signed_parts_reproduce_the_original_packet_only_for_the_bound_request() {
        let mut q = request();
        let actor = ml_dsa_87::generate_key_pair([17; 32]);
        let owner = ml_dsa_87::generate_key_pair([18; 32]);
        q.actor = actor_id(&actor.verification_key);
        let payout = Hash64::from_u64_word(19);
        let bond = PalwBondKeyV2(q.bond);
        let msg = panel_payee::message(&[42; 64], &[43; 64], q.actor, bond, payout);
        let a = ml_dsa_87::sign(&actor.signing_key, &msg, panel_payee::DOMAIN, [25; 32]).unwrap();
        let b = ml_dsa_87::sign(&owner.signing_key, &msg, panel_payee::DOMAIN, [26; 32]).unwrap();
        let pin = signing_journal::digest(&q).unwrap();
        let mut first = pin.as_byte_slice().to_vec();
        first.extend_from_slice(actor.verification_key.as_slice());
        first.extend_from_slice(a.as_slice());
        let mut second = pin.as_byte_slice().to_vec();
        second.extend_from_slice(b.as_slice());
        assert_eq!(
            assemble(&q, payout, &first, &second).unwrap(),
            panel_payee::payload(&actor.verification_key, bond, payout, &a, &b)
        );
        assert!(assemble(&q, payout, &second, &first).is_err());
        assert!(assemble(&q, payout, &first, &[]).is_err());
        assert!(assemble(&q, payout, &first, &second[1..]).is_err());
        first[64] ^= 1;
        assert!(assemble(&q, payout, &first, &second).is_err());
        first[64] ^= 1;
        q.parent = Hash64::from_u64_word(31);
        assert!(assemble(&q, payout, &first, &second).is_err());
    }

    #[test]
    fn split_journal_recovers_the_same_reply_and_rejects_an_unresolved_intent() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("actor");
        let mut q = request();
        let binding = signing_journal::digest(&q).unwrap();
        assert_eq!(retain(&path, binding, &q, || Ok(vec![2])).unwrap(), vec![2]);
        assert_eq!(retain(&path, binding, &q, || panic!()).unwrap(), vec![2]);
        let incomplete = root.path().join("owner");
        assert!(retain(&incomplete, binding, &q, || Err(error("interrupted"))).is_err());
        assert!(retain(&incomplete, binding, &q, || panic!()).is_err());
        q.parent = Hash64::from_u64_word(12);
        assert!(retain(&path, binding, &q, || panic!()).is_err());
        assert!(retain(&path, signing_journal::digest(&q).unwrap(), &q, || panic!()).is_err());
    }

    #[test]
    fn legacy_authority_and_split_have_distinct_key_requirements() {
        let q = request();
        let params = palw_t12_shipped_params();
        let mut cfg = json!({"genesis":q.genesis,"assignment":q.assignment,"bond":q.bond,"actor_seed":"actor","bond_seed":"owner"});
        let old: Authority = serde_json::from_value(cfg.clone()).unwrap();
        assert!(old.split.is_none() && old.actor_seed.is_some() && old.bond_seed.is_some());
        let payout = Hash64::from_u64_word(8);
        cfg["split"] = json!({"role":"owner","actor":q.actor,"payout":payout,"params":params.consensus_params_id(),"schedule":params.consensus_schedule_id()});
        let both: Authority = serde_json::from_value(cfg.clone()).unwrap();
        assert!(both.split.as_ref().unwrap().key(&both).is_err());
        cfg.as_object_mut().unwrap().remove("actor_seed");
        let only: Authority = serde_json::from_value(cfg.clone()).unwrap();
        let scope = only.split.as_ref().unwrap();
        assert_eq!(scope.key(&only).unwrap(), Path::new("owner"));
        assert!(scope.check(&params, q.actor, &q, payout).is_err());
        cfg["split"]["role"] = json!("actor");
        let wrong: Authority = serde_json::from_value(cfg.clone()).unwrap();
        assert!(wrong.split.as_ref().unwrap().key(&wrong).is_err());
        cfg.as_object_mut().unwrap().remove("bond_seed");
        cfg["actor_seed"] = json!("actor");
        let actor: Authority = serde_json::from_value(cfg).unwrap();
        assert_eq!(actor.split.as_ref().unwrap().key(&actor).unwrap(), Path::new("actor"));
    }
}
