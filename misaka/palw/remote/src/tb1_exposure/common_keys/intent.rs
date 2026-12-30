//! Operator and owner may use separate machines. Only the signed request travels.
use super::{COMMON_KEY_FILES, existing_common_role_keys, read_key, read_operator_seed, retain_once};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2, palw_operator_id_v2},
    palw_tb1::{
        common_keys::channel_commitment,
        common_role::{
            CommonRoleSeat, CommonRoleTerms,
            intent::{self, Statement},
        },
    },
};
use libcrux_ml_dsa::ml_dsa_87;
use std::{error::Error, path::Path};

#[allow(clippy::too_many_arguments)]
pub fn request(
    params: &Params,
    state: &PalwChainStateV2,
    clock: (u64, u64),
    round: Hash64,
    terms: CommonRoleTerms,
    bond: PalwBondKeyV2,
    operator_seed: &Path,
    custody: &Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    existing_common_role_keys(custody)?;
    let operator = ml_dsa_87::generate_key_pair(read_operator_seed(operator_seed)?);
    let participant = CommonRoleSeat { bond, operator: palw_operator_id_v2(operator.verification_key.as_slice()) };
    let mut workers = Vec::with_capacity(4);
    let mut keys = [Hash64::default(); 4];
    for (key, file) in keys.iter_mut().zip(COMMON_KEY_FILES) {
        let pair = ml_dsa_87::generate_key_pair(read_key(&custody.join("common-87-keys").join(file))?);
        *key = channel_commitment(pair.verification_key.as_slice().try_into()?);
        workers.push(pair);
    }
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    let statement = Statement { network, round, terms, participant, keys };
    statement.review(params, state, clock.0, clock.1, false)?;
    let proof = worker_bundle(&statement, &workers, custody)?;
    complete_request(&statement, &proof, &operator, custody)
}

fn worker_bundle(statement: &Statement, workers: &[ml_dsa_87::MLDSA87KeyPair], custody: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    let message = statement.message(false);
    if workers.len() != 4 {
        return Err("expected four existing ROLE keys".into());
    }
    for (key, expected) in workers.iter().zip(statement.keys) {
        if channel_commitment(key.verification_key.as_slice().try_into()?) != expected {
            return Err("worker differs from the authorized enrollment".into());
        }
    }
    retain_once(custody, &format!("role-intent-worker-{}", statement.round), &message)?;
    let mut out = Vec::new();
    for (key, domain) in workers.iter().zip(intent::PURPOSES) {
        let sig = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, &message, domain, [0; 32]).map_err(|_| "ROLE worker signing failed")?;
        out.extend_from_slice(key.verification_key.as_slice());
        out.extend_from_slice(sig.as_slice());
    }
    Ok(out)
}

/// Load the original duty, EXEC, PANEL and ROLE keys in their canonical order.
/// No key generation or replacement is permitted on the signing path.
pub fn existing_worker_pairs(custody: &Path) -> Result<Vec<ml_dsa_87::MLDSA87KeyPair>, Box<dyn Error>> {
    existing_common_role_keys(custody)?;
    let mut workers = Vec::with_capacity(4);
    for file in COMMON_KEY_FILES {
        workers.push(ml_dsa_87::generate_key_pair(read_key(&custody.join("common-87-keys").join(file))?));
    }
    Ok(workers)
}

/// With separate custody, the holder never opens the owner's seed. If the
/// operator is a third key it signs here, otherwise the owner finishes below.
pub fn resident_bundle(statement: &Statement, custody: &Path, operator: Option<&Path>) -> Result<Vec<u8>, Box<dyn Error>> {
    let workers = existing_worker_pairs(custody)?;
    let key = operator.map(read_operator_seed).transpose()?.map(ml_dsa_87::generate_key_pair);
    if key.as_ref().is_some_and(|k| palw_operator_id_v2(k.verification_key.as_slice()) != statement.participant.operator) {
        return Err("wrong resident operator seed".into());
    }
    let proof = worker_bundle(statement, &workers, custody)?;
    if let Some(operator) = key { complete_request(statement, &proof, &operator, custody) } else { Ok(proof) }
}

pub fn complete_request(
    statement: &Statement,
    proof: &[u8],
    operator: &ml_dsa_87::MLDSA87KeyPair,
    journal: &Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let message = statement.message(false);
    statement.check_workers(&message, proof)?;
    if palw_operator_id_v2(operator.verification_key.as_slice()) != statement.participant.operator {
        return Err("operator differs from the enrollment".into());
    }
    retain_once(journal, &format!("role-intent-operator-{}", statement.round), &message)?;
    let signature =
        kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&operator.signing_key, &message, intent::OPERATOR, [0; 32]).map_err(|_| "ROLE operator signing failed")?;
    let bytes = [message.as_slice(), operator.verification_key.as_slice(), signature.as_slice(), proof].concat();
    Statement::request(&bytes)?;
    Ok(bytes)
}

#[allow(clippy::too_many_arguments)]
pub fn authorize(
    params: &Params,
    state: &PalwChainStateV2,
    clock: (u64, u64),
    request: &[u8],
    approved: Hash64,
    withdraw: bool,
    owner_seed: &Path,
    journal: &Path,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let statement = Statement::request(request)?;
    if statement.id() != approved {
        return Err("unreviewed ROLE intent".into());
    }
    statement.review(params, state, clock.0, clock.1, withdraw)?;
    let bond = state.bond(&statement.participant.bond).ok_or("missing candidate bond")?;
    let owner = ml_dsa_87::generate_key_pair(read_operator_seed(owner_seed)?);
    if bond.pubkey.as_slice() != owner.verification_key.as_slice() {
        return Err("wrong candidate owner".into());
    }
    let mut message = statement.message(withdraw);
    let record = format!("role-intent-owner-{}", statement.round);
    let cancellation = format!("{record}-withdrawn");
    if !withdraw && journal.join(&cancellation).try_exists()? {
        return Err("ROLE intent already withdrawn locally".into());
    }
    retain_once(journal, if withdraw { &cancellation } else { &record }, &message)?;
    let signature = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&owner.signing_key, &message, intent::OWNER, [0; 32]).map_err(|_| "TB1 owner consent failed")?;
    let header_len = message.len();
    message.extend_from_slice(signature.as_slice());
    if !withdraw {
        message.extend_from_slice(&request[header_len..]);
    }
    if !intent::framed(&message) {
        return Err("invalid signed ROLE intent".into());
    }
    Ok(message)
}
