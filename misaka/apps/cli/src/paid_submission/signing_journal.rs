//! Local, non-rollback signing stages. A durable intent is never a retry permit.
//! Callers hold their existing outbox lease. Only a returned Fresh token may
//! invoke a signer; restart can reuse a completed result, never a bare intent.
use super::{error, persist_new, write_new_json};
use crate::{CliError, CliResult};
use kaspa_consensus_core::Hash64;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

const MAX_INTENT_BYTES: usize = 64 << 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    version: u8,
    binding: Hash64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u8,
    binding: Hash64,
    request: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Completed {
    version: u8,
    binding: Hash64,
    request: Hash64,
    payload: serde_json::Value,
    payload_digest: Hash64,
}

pub(crate) fn digest<T: Serialize>(value: &T) -> Result<Hash64, CliError> {
    let bytes = serde_json::to_vec(value).map_err(error)?;
    let mut hash = blake2b_simd::State::new();
    hash.update(b"MISAKA/local-signing-journal/v1");
    hash.update(&(bytes.len() as u64).to_be_bytes());
    hash.update(&bytes);
    Ok(Hash64::from_bytes(*hash.finalize().as_array()))
}

fn read_bytes(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, CliError> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(error(why)),
    };
    let metadata = file.metadata().map_err(error)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(error("signing journal is not a bounded regular file"));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() > limit {
        return Err(error("signing journal exceeds its bound"));
    }
    Ok(Some(bytes))
}

pub(super) fn read<T: DeserializeOwned>(path: &Path, limit: usize) -> Result<Option<T>, CliError> {
    read_bytes(path, limit)?.map(|bytes| serde_json::from_slice(&bytes).map_err(error)).transpose()
}

/// The caller has validated this completed packet. Publish its exact bytes
/// without a signer, a replacement grant or serialization changes.
pub(super) fn publish_exact(source: &Path, output: &Path, limit: usize) -> CliResult {
    let bytes = read_bytes(source, limit)?.ok_or_else(|| error("original completed packet is missing"))?;
    persist_new(output, |file| file.write_all(&bytes).map_err(error))
}

/// Bind public inputs without silently upgrading or replacing any prior record.
pub(super) fn retain<T: Serialize>(path: &Path, value: &T, limit: usize) -> CliResult {
    let expected = serde_json::to_value(value).map_err(error)?;
    if serde_json::to_vec(&expected).map_err(error)?.len() > limit {
        return Err(error("signing journal binding exceeds its bound"));
    }
    match read::<serde_json::Value>(path, limit)? {
        Some(actual) if actual == expected => Ok(()),
        Some(_) => Err(error("signing journal input, profile, key, parent or original clock changed")),
        None => write_new_json(path, value),
    }
}

fn private_directory(path: &Path) -> CliResult {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {
            if let Some(parent) = path.parent() {
                File::open(parent).and_then(|f| f.sync_all()).map_err(error)?;
            }
        }
        Err(why) if why.kind() == io::ErrorKind::AlreadyExists => (),
        Err(why) => return Err(error(why)),
    }
    let metadata = path.symlink_metadata().map_err(error)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(error("signing journal requires an existing private, nonsymlink directory"));
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct Journal {
    directory: PathBuf,
    binding: Hash64,
}

pub(crate) enum Step<T> {
    Saved(T),
    Fresh(Pending),
}

/// Not Clone: a successful reservation gives one in-process signing opportunity.
/// Dropping it, including on error or panic, leaves the durable intent in place.
pub(crate) struct Pending {
    intent_path: PathBuf,
    result_path: PathBuf,
    intent: Intent,
    limit: usize,
}

impl Journal {
    /// A retained outer reservation proves the scope was already fsynced.
    /// Its absence is data loss, never evidence that signing did not begin.
    pub(super) fn resume(directory: &Path, binding: Hash64) -> Result<Self, CliError> {
        let metadata = directory.symlink_metadata().map_err(error)?;
        if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
            return Err(error("protected stop: reserved signing directory is absent or invalid"));
        }
        let scope: Scope = read(&directory.join("scope.json"), 4096)?
            .ok_or_else(|| error("protected stop: reserved signing journal lost its original scope; no new signing is authorized"))?;
        if scope != (Scope { version: 1, binding }) {
            return Err(error("reserved signing scope differs from the original grant"));
        }
        Ok(Self { directory: directory.to_path_buf(), binding })
    }

    pub(crate) fn open(directory: &Path, binding: Hash64) -> Result<Self, CliError> {
        private_directory(directory)?;
        let scope = Scope { version: 1, binding };
        let path = directory.join("scope.json");
        if read::<Scope>(&path, 4096)?.is_none()
            && fs::read_dir(directory).map_err(error)?.next().transpose().map_err(error)?.is_some()
        {
            return Err(error("signing journal lost its original scope; preserve all retained stages"));
        }
        retain(&path, &scope, 4096)?;
        Ok(Self { directory: directory.to_path_buf(), binding })
    }

    pub(crate) fn inspect<T: DeserializeOwned>(
        &self,
        name: &str,
        request: &impl Serialize,
        limit: usize,
    ) -> Result<Option<T>, CliError> {
        if name.is_empty() || name.len() > 64 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(error("invalid signing journal stage name"));
        }
        let intent = Intent { version: 1, binding: self.binding, request: serde_json::to_value(request).map_err(error)? };
        if serde_json::to_vec(&intent).map_err(error)?.len() > MAX_INTENT_BYTES {
            return Err(error("signing request exceeds its retained bound"));
        }
        let intent_path = self.directory.join(format!("{name}.intent.json"));
        let result_path = self.directory.join(format!("{name}.completed.json"));
        let prior = read::<Intent>(&intent_path, MAX_INTENT_BYTES)?;
        let completed = read::<Completed>(&result_path, limit)?;
        if let Some(prior) = prior {
            if prior != intent {
                return Err(error("signing stage request differs from its immutable intent"));
            }
            if let Some(completed) = completed {
                if completed.version != 1
                    || completed.binding != self.binding
                    || completed.request != digest(&intent)?
                    || completed.payload_digest != digest(&completed.payload)?
                {
                    return Err(error("completed signing stage differs from its original request or bytes"));
                }
                return serde_json::from_value(completed.payload).map(Some).map_err(error);
            }
            return Err(error(format!(
                "protected stop: signing stage {name} has an intent but no completed result; retain the journal and recover the original completed bytes; automatic re-signing is forbidden"
            )));
        }
        if completed.is_some() {
            return Err(error("completed signing stage lost its original intent; no new signing is authorized"));
        }
        Ok(None)
    }

    /// Preflight every parallel signer before any new one is called. This read
    /// does not reserve anything and cannot upgrade an ambiguous prior intent.
    pub(super) fn check(&self, name: &str, request: &impl Serialize, limit: usize) -> CliResult {
        self.inspect::<serde_json::Value>(name, request, limit).map(|_| ())
    }

    pub(crate) fn begin<T: DeserializeOwned>(&self, name: &str, request: &impl Serialize, limit: usize) -> Result<Step<T>, CliError> {
        if let Some(value) = self.inspect(name, request, limit)? {
            return Ok(Step::Saved(value));
        }
        let intent = Intent { version: 1, binding: self.binding, request: serde_json::to_value(request).map_err(error)? };
        let intent_path = self.directory.join(format!("{name}.intent.json"));
        let result_path = self.directory.join(format!("{name}.completed.json"));
        // Noclobber plus file/directory fsync precede every call to a signer.
        // A competing writer that loses this creation receives no Fresh token.
        write_new_json(&intent_path, &intent)?;
        Ok(Step::Fresh(Pending { intent_path, result_path, intent, limit }))
    }
}

impl Pending {
    pub(crate) fn complete(self, value: &impl Serialize) -> CliResult {
        if read::<Intent>(&self.intent_path, MAX_INTENT_BYTES)?.as_ref() != Some(&self.intent) {
            return Err(error("signing intent changed before completion; retain the original result"));
        }
        let payload = serde_json::to_value(value).map_err(error)?;
        let completed = Completed {
            version: 1,
            binding: self.intent.binding,
            request: digest(&self.intent)?,
            payload_digest: digest(&payload)?,
            payload,
        };
        if serde_json::to_vec(&completed).map_err(error)?.len() > self.limit {
            return Err(error("completed signature exceeds its journal bound; original intent remains reserved"));
        }
        write_new_json(&self.result_path, &completed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal(dir: &Path, id: u64) -> Journal {
        Journal::open(&dir.join("signing"), Hash64::from_u64_word(id)).unwrap()
    }

    #[test]
    fn crash_after_intent_never_authorizes_another_signature() {
        let dir = tempfile::tempdir().unwrap();
        let original = journal(dir.path(), 1);
        let request = serde_json::json!({"parent": 3, "deadline": 20, "key": 4});
        let Step::<Vec<u8>>::Fresh(token) = original.begin("payee", &request, 4096).unwrap() else {
            panic!("fresh");
        };
        drop(token); // Fault: external signer may already have exposed its response.
        drop(original);
        let reopened = journal(dir.path(), 1);
        for _ in 0..3 {
            let why = reopened.begin::<Vec<u8>>("payee", &request, 4096).err().unwrap();
            assert!(why.msg.contains("automatic re-signing is forbidden"));
        }
        assert!(dir.path().join("signing/payee.intent.json").is_file());
        assert!(!dir.path().join("signing/payee.completed.json").exists());
    }

    #[test]
    fn crash_after_completed_stage_restores_identical_bytes_without_fresh_token() {
        let dir = tempfile::tempdir().unwrap();
        let request = serde_json::json!({"parent": 3, "expiry": 20, "fee": 4});
        let Step::<Vec<u8>>::Fresh(token) = journal(dir.path(), 1).begin("fund", &request, 4096).unwrap() else {
            panic!("fresh");
        };
        let signed = vec![0, 255, 3, 4, 0, 88];
        token.complete(&signed).unwrap(); // Fault: outer packet was not published.
        for _ in 0..3 {
            let Step::<Vec<u8>>::Saved(restored) = journal(dir.path(), 1).begin("fund", &request, 4096).unwrap() else {
                panic!("completed stage must not sign");
            };
            assert_eq!(restored, signed);
        }
    }

    #[test]
    fn restart_cannot_change_scope_parent_expiry_key_fee_or_payload() {
        let dir = tempfile::tempdir().unwrap();
        let original = journal(dir.path(), 1);
        let request = serde_json::json!({"parent": 3, "expiry": 20, "key": 4, "fee": 5, "payload": 6});
        let Step::<Vec<u8>>::Fresh(token) = original.begin("sign", &request, 4096).unwrap() else {
            panic!("fresh");
        };
        token.complete(&vec![1u8, 2]).unwrap();
        assert!(Journal::open(&dir.path().join("signing"), Hash64::from_u64_word(2)).is_err());
        for field in ["parent", "expiry", "key", "fee", "payload"] {
            let mut changed = request.clone();
            changed[field] = serde_json::json!(99);
            assert!(original.begin::<Vec<u8>>("sign", &changed, 4096).is_err());
        }
    }

    #[test]
    fn missing_or_corrupted_completion_cannot_be_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let original = journal(dir.path(), 1);
        let Step::<Vec<u8>>::Fresh(token) = original.begin("reply", &1, 4096).unwrap() else {
            panic!("fresh");
        };
        token.complete(&vec![9u8]).unwrap();
        let path = dir.path().join("signing/reply.completed.json");
        let mut saved: serde_json::Value = read(&path, 4096).unwrap().unwrap();
        saved["payload"] = serde_json::json!([8]);
        fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(original.begin::<Vec<u8>>("reply", &1, 4096).is_err());
        fs::remove_file(&path).unwrap();
        assert!(original.begin::<Vec<u8>>("reply", &1, 4096).is_err());
    }

    #[test]
    fn stage_bounds_and_lost_intent_preserve_the_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let original = journal(dir.path(), 1);
        let Step::<Vec<u8>>::Fresh(token) = original.begin("limited", &1, 64).unwrap() else {
            panic!("fresh");
        };
        assert!(token.complete(&vec![1u8; 80]).is_err());
        assert!(original.begin::<Vec<u8>>("limited", &1, 4096).is_err());
        let Step::<Vec<u8>>::Fresh(token) = original.begin("kept", &1, 4096).unwrap() else {
            panic!("fresh");
        };
        token.complete(&vec![1u8]).unwrap();
        fs::remove_file(dir.path().join("signing/kept.intent.json")).unwrap();
        assert!(original.begin::<Vec<u8>>("kept", &1, 4096).is_err());
    }

    #[test]
    fn another_stage_can_start_only_after_its_own_unspent_intent_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let original = journal(dir.path(), 1);
        let Step::<Vec<u8>>::Fresh(token) = original.begin("first", &1, 4096).unwrap() else {
            panic!("fresh");
        };
        token.complete(&vec![1u8]).unwrap();
        let Step::<Vec<u8>>::Saved(_) = original.begin("first", &1, 4096).unwrap() else {
            panic!("saved");
        };
        let Step::<Vec<u8>>::Fresh(token) = original.begin("second", &2, 4096).unwrap() else {
            panic!("fresh");
        };
        drop(token);
        assert!(original.begin::<Vec<u8>>("second", &2, 4096).is_err());
        assert!(original.begin::<Vec<u8>>("../replacement", &2, 4096).is_err());
    }

    #[test]
    fn preflight_is_read_only_and_an_ambiguous_parallel_stage_blocks_before_calling_signers() {
        let dir = tempfile::tempdir().unwrap();
        let original = journal(dir.path(), 1);
        original.check("unstarted", &1, 4096).unwrap();
        assert!(!dir.path().join("signing/unstarted.intent.json").exists());
        let Step::<Vec<u8>>::Fresh(token) = original.begin("ambiguous", &2, 4096).unwrap() else {
            panic!("fresh");
        };
        drop(token);
        let mut signer_calls = 0;
        let checked = (|| -> CliResult {
            original.check("unstarted", &1, 4096)?;
            original.check("ambiguous", &2, 4096)?;
            signer_calls += 1;
            Ok(())
        })();
        assert!(checked.is_err());
        assert_eq!(signer_calls, 0);
        assert!(!dir.path().join("signing/unstarted.intent.json").exists());
    }

    #[test]
    fn completed_packet_publish_after_crash_preserves_every_byte_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("exec-ready.json");
        let packet = dir.path().join("exec.json");
        // Opaque completed bytes: this tests publication, not consensus acceptance.
        let bytes = b" { \"signature\" : [0,255,7], \"originalParent\" : 3 }\n";
        fs::write(&ready, bytes).unwrap(); // Fault: process died before final publication.
        publish_exact(&ready, &packet, 4096).unwrap();
        assert_eq!(fs::read(&packet).unwrap(), bytes);
        assert!(publish_exact(&ready, &packet, 4096).is_err());
        fs::write(&ready, b"changed packet").unwrap();
        assert!(publish_exact(&ready, &packet, 4096).is_err());
        assert_eq!(fs::read(&packet).unwrap(), bytes);
    }

    #[test]
    fn retained_grant_with_missing_scope_cannot_become_a_fresh_journal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("signing");
        let binding = Hash64::from_u64_word(1);
        Journal::open(&path, binding).unwrap(); // Outer reservation follows this fsync.
        fs::remove_file(path.join("scope.json")).unwrap();
        assert!(Journal::resume(&path, binding).is_err());
        assert!(!path.join("scope.json").exists());
        fs::remove_dir(&path).unwrap();
        assert!(Journal::resume(&path, binding).is_err());
        assert!(!path.exists());
    }
}
