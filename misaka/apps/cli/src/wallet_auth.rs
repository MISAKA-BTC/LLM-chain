//! Offline construction of account-policy carriers. Signing keys stay with the detached signers.
use crate::{CliError, CliResult, exit};
use clap::Subcommand;
use kaspa_hashes::Hash64;
use misaka_pq_auth::account::{
    AccountPolicy, COMMAND_MAGIC, KEY_PAIR_BYTES, POSSESSION, RECOVER, RECOVERY_POSSESSION, REGISTER, ROTATE, SIGNATURE_PAIR_BYTES,
};
use serde::Deserialize;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

mod recovery_key;
#[cfg(unix)]
pub(crate) use recovery_key::custodian::piped_key_password;

#[derive(Debug, Subcommand)]
pub enum AuthCmd {
    /// Offline recovery custodian only. Create an encrypted FIPS 205 key in a 0700 directory on separate media.
    /// Pipe the independent recovery password on stdin (raw bytes including any newline).
    #[cfg(unix)]
    RecoveryGenerate {
        #[arg(long)]
        out: String,
    },
    /// Copy an encrypted offline recovery key to another private directory and verify the reopened copy.
    /// Pipe the independent recovery password on stdin (raw bytes including any newline).
    #[cfg(unix)]
    RecoveryBackup {
        #[arg(long)]
        key_file: PathBuf,
        #[arg(long)]
        out: String,
    },
    /// Offline only. Reopen the encrypted recovery file and export just its public credential as JSON.
    /// Pipe the independent recovery password on stdin (raw bytes including any newline).
    #[cfg(unix)]
    RecoveryPublic {
        #[arg(long)]
        key_file: PathBuf,
    },
    /// Combine key pubkey JSON and recovery-public JSON into a public new_keys or --backup-keys file.
    PairPublic {
        #[arg(long)]
        ml_public: PathBuf,
        #[arg(long)]
        slh_public: PathBuf,
        #[arg(long)]
        out: String,
    },
    /// Prepare a native UTXO input digest, or verify a detached signature and print its witness.
    Spend {
        manifest: PathBuf,
        #[arg(long)]
        authorization: Option<PathBuf>,
    },
    /// Print the next generation, key commitment, digest and exact signature contexts.
    Prepare { manifest: PathBuf },
    /// Verify detached binary signatures and print the complete LMCAUTH1 payload as hex.
    Assemble {
        manifest: PathBuf,
        #[arg(long)]
        authorization: PathBuf,
        #[arg(long)]
        possession: Option<PathBuf>,
    },
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Operation {
    Register,
    Rotate,
    Recover,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Prior {
    generation: u64,
    key_commitment: Hash64,
    require_both_for_spend: bool,
    keys: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    network_domain: Hash64,
    owner: Hash64,
    operation: Operation,
    prior: Option<Prior>,
    new_keys: PathBuf,
    require_both_for_spend: bool,
}

fn error(message: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, message.to_string())
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>, CliError> {
    let mut data = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut data))
        .map_err(|e| error(format!("{}: {e}", path.display())))?;
    if data.len() > limit {
        return Err(error("input exceeds account policy size limit"));
    }
    Ok(data)
}

impl AuthCmd {
    pub fn run(self) -> CliResult {
        let (manifest, signatures) = match self {
            #[cfg(unix)]
            Self::RecoveryGenerate { out } => return recovery_key::custodian::generate(&out),
            #[cfg(unix)]
            Self::RecoveryBackup { key_file, out } => return recovery_key::custodian::backup(&key_file, &out),
            #[cfg(unix)]
            Self::RecoveryPublic { key_file } => return recovery_key::custodian::public(&key_file),
            Self::PairPublic { ml_public, slh_public, out } => return recovery_key::pair(&ml_public, &slh_public, &out),
            Self::Spend { manifest, authorization } => return spend(&manifest, authorization.as_deref()),
            Self::Prepare { manifest } => (manifest, None),
            Self::Assemble { manifest, authorization, possession } => (manifest, Some((authorization, possession))),
        };
        let m: Manifest = serde_json::from_slice(&read(&manifest, 65536)?).map_err(error)?;
        let dir = manifest.parent().unwrap_or(Path::new("."));
        let next_keys = read(&dir.join(m.new_keys), KEY_PAIR_BYTES)?;
        let prior = m.prior.as_ref().map(|p| AccountPolicy {
            owner: m.owner,
            generation: p.generation,
            key_commitment: p.key_commitment,
            require_both_for_spend: p.require_both_for_spend,
        });
        let (tag, domain, successor_domain) = match (m.operation, prior) {
            (Operation::Register, None) => (0, REGISTER, None),
            (Operation::Rotate, Some(_)) => (1, ROTATE, Some(POSSESSION)),
            (Operation::Recover, Some(p)) if p.require_both_for_spend == m.require_both_for_spend => {
                (2, RECOVER, Some(RECOVERY_POSSESSION))
            }
            _ => return Err(error("operation disagrees with prior account policy")),
        };
        let (next, digest) = AccountPolicy::prepare(m.network_domain, m.owner, prior.as_ref(), &next_keys, m.require_both_for_spend)
            .ok_or_else(|| error("invalid native owner, key set or successor generation"))?;
        let old_keys = match &m.prior {
            Some(p) => {
                let keys = read(&dir.join(&p.keys), KEY_PAIR_BYTES)?;
                if !prior.unwrap().matches_keys(&keys) {
                    return Err(error("old keys differ from the prior commitment"));
                }
                keys
            }
            None => vec![],
        };
        let Some((authorization, possession)) = signatures else {
            println!(
                "{}",
                serde_json::json!({
                    "networkDomain": m.network_domain, "owner": m.owner, "generation": next.generation, "keyCommitment": next.key_commitment,
                    "requireBothForSpend": next.require_both_for_spend, "digest": digest,
                    "authorizationDomain": std::str::from_utf8(domain).map_err(error)?,
                    "possessionDomain": successor_domain.map(std::str::from_utf8).transpose().map_err(error)?,
                })
            );
            return Ok(());
        };
        if possession.is_some() != successor_domain.is_some() {
            return Err(error("incorrect successor signature presence"));
        }
        let auth = read(&authorization, SIGNATURE_PAIR_BYTES)?;
        let proof = possession.map(|p| read(&p, SIGNATURE_PAIR_BYTES)).transpose()?.unwrap_or_default();
        let verified = match (m.operation, prior) {
            (Operation::Register, None) => {
                AccountPolicy::enroll(m.network_domain, m.owner, None, &next_keys, &auth, m.require_both_for_spend)
            }
            (Operation::Rotate, Some(p)) => p.rotate(m.network_domain, &old_keys, &auth, &next_keys, &proof, m.require_both_for_spend),
            (Operation::Recover, Some(p)) => p.recover(m.network_domain, &old_keys, &auth, &next_keys, &proof),
            _ => None,
        };
        if verified != Some(next) {
            return Err(error("account authorization or successor possession failed verification"));
        }
        let mut payload = COMMAND_MAGIC.to_vec();
        payload.push(tag);
        payload.extend_from_slice(m.owner.as_byte_slice());
        payload.push(u8::from(m.require_both_for_spend));
        if prior.is_some() {
            payload.extend_from_slice(&old_keys);
        } else {
            payload.extend_from_slice(&next_keys);
        }
        payload.extend_from_slice(&auth);
        if prior.is_some() {
            payload.extend_from_slice(&next_keys);
            payload.extend_from_slice(&proof);
        }
        println!("{}", faster_hex::hex_string(&payload));
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpendManifest {
    network_domain: Hash64,
    owner: Hash64,
    policy: Prior,
    transaction: kaspa_consensus_core::tx::Transaction,
    entries: Vec<kaspa_consensus_core::tx::UtxoEntry>,
    input_index: usize,
}

fn spend(manifest: &Path, authorization: Option<&Path>) -> CliResult {
    use kaspa_consensus_core::{
        hashing::sighash::Mldsa87SigHashReusedValuesUnsync, mldsa87_primitives::p2pkh_mldsa87_payload, pq_accounts::native,
        tx::PopulatedTransaction,
    };
    let m: SpendManifest = serde_json::from_slice(&read(manifest, 16 * 1024 * 1024)?).map_err(error)?;
    if m.entries.len() != m.transaction.inputs.len() || m.input_index >= m.entries.len() {
        return Err(error("provide one UTXO entry per input and a valid input_index"));
    }
    let spk = &m.entries[m.input_index].script_public_key;
    let refund = kaspa_txscript::script_class::parse_evm_deposit_lock(spk);
    if p2pkh_mldsa87_payload(refund.as_ref().map_or(spk, |r| &r.refund_script_public_key)) != Some(m.owner) {
        return Err(error("UTXO owner differs from the account policy"));
    }
    let policy = AccountPolicy {
        owner: m.owner,
        generation: m.policy.generation,
        key_commitment: m.policy.key_commitment,
        require_both_for_spend: m.policy.require_both_for_spend,
    };
    if m.transaction.inputs[m.input_index].sig_op_count != if policy.require_both_for_spend { 2 } else { 1 } {
        return Err(error("input sig_op_count differs from the account policy"));
    }
    let keys = read(&manifest.parent().unwrap_or(Path::new(".")).join(m.policy.keys), KEY_PAIR_BYTES)?;
    if !policy.matches_keys(&keys) {
        return Err(error("public keys differ from the policy commitment"));
    }
    let tx = PopulatedTransaction::new(&m.transaction, m.entries);
    let digest = native::digest(m.network_domain, &tx, m.input_index, &Mldsa87SigHashReusedValuesUnsync::new());
    if let Some(path) = authorization {
        let signatures = read(path, SIGNATURE_PAIR_BYTES)?;
        let witness = [native::MAGIC.as_slice(), &keys, &signatures].concat();
        if !native::verify(policy, digest, &witness) {
            return Err(error("invalid native spend authorization"));
        }
        println!("{}", faster_hex::hex_string(&witness));
    } else {
        println!(
            "{}",
            serde_json::json!({"owner":m.owner, "generation":policy.generation, "input_index":m.input_index,
            "digest":policy.operation_message(digest), "context":std::str::from_utf8(native::DOMAIN).unwrap()})
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_hashes::blake2b_512_address_payload;
    use std::fs;

    #[test]
    fn enrollment_binds_owner_and_rejects_missing_recovery_signature() {
        let dir = tempfile::tempdir().unwrap();
        let ml = libcrux_ml_dsa::ml_dsa_87::generate_key_pair([17; 32]);
        let keys = [ml.verification_key.as_slice(), &[8; 64]].concat();
        let owner = blake2b_512_address_payload(ml.verification_key.as_slice());
        fs::write(dir.path().join("public"), &keys).unwrap();
        let manifest = dir.path().join("manifest.json");
        let network = Hash64::from_u64_word(9);
        let mut body = serde_json::json!({"network_domain": network, "owner": owner, "operation": "register",
            "new_keys": "public", "require_both_for_spend": false});
        fs::write(&manifest, body.to_string()).unwrap();
        assert!(AuthCmd::Prepare { manifest: manifest.clone() }.run().is_ok());
        let (_, digest) = AccountPolicy::prepare(network, owner, None, &keys, false).unwrap();
        let signature = libcrux_ml_dsa::ml_dsa_87::sign(&ml.signing_key, digest.as_byte_slice(), REGISTER, [5; 32]).unwrap();
        let authorization = dir.path().join("authorization");
        fs::write(&authorization, signature.as_slice()).unwrap();
        assert!(AuthCmd::Assemble { manifest: manifest.clone(), authorization, possession: None }.run().is_err());
        body["owner"] = serde_json::json!(Hash64::from_u64_word(7));
        fs::write(&manifest, body.to_string()).unwrap();
        assert!(AuthCmd::Prepare { manifest }.run().is_err());
    }
}
