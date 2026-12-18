//! Crash recovery for the RPC miner. A file means "may have been sent", never
//! "acknowledged". Neither the journal nor the retained capture is disposable.
use super::*;
use kaspa_consensus_core::{
    hashing::header::pre_pow_hash_64,
    palw_attempt_material_v3::{PalwAttemptMaterialEnvelopeV3, verify_ready_signature_v3},
    palw_attempt_v2::{PalwAttemptEnvelopeV2, attempt_id_v2, palw_nonce_bucket_v1},
};
use kaspa_rpc_core::RpcRawBlock;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// One writer for the entire state directory, including the signature journal.
/// Acquire before reading the journal and keep the lock for the miner lifetime.
pub struct SubmissionStore {
    _lock: File,
    dir: PathBuf,
}

// Local JSON read limit, checked on write as well. No model material in the record.
const MAX_RECORD: u64 = 512 << 20;
const RECORD_DOMAIN: &[u8] = b"misaka-palw/remote/submission/v1";
const CAPTURE_DOMAIN: &[u8] = b"misaka-palw/remote/capture/v1";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmissionV1 {
    checkpoint: (String, u64, Hash64),
    template_digest: Hash64,
    facts: ProducerFactsSummary,
    capture: Hash64,
    block: RpcRawBlock,
}

fn checkpoint(cfg: &MinerConfig) -> (String, u64, Hash64) {
    let pin = &cfg.quorum.checkpoint;
    (pin.network_id.clone(), pin.daa_score, pin.block_hash)
}

fn digest(domain: &[u8], bytes: &[u8]) -> Hash64 {
    let mut state = crate::keyed(domain);
    state.update(bytes);
    crate::finish(state)
}

impl SubmissionStore {
    pub fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let lock = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(root.join("miner.lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        let dir = root.join("submissions-v1");
        fs::create_dir_all(&dir)?;
        File::open(root)?.sync_all()?;
        Ok(Self { _lock: lock, dir })
    }

    fn check_capture(&self, id: Hash64, expected: Hash64) -> io::Result<()> {
        let path = self.dir.parent().unwrap().join("material").join(id.to_string());
        let mut file = File::open(&path)?;
        let mut hash = crate::keyed(CAPTURE_DOMAIN);
        let mut buf = [0u8; 32768];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        if crate::finish(hash) != expected {
            return Err(io::Error::other("retained capture changed"));
        }
        Ok(())
    }

    pub(super) fn save(
        &self,
        cfg: &MinerConfig,
        template: &AcceptedTemplate,
        block: &Block,
        mounted: &MountedAttempt,
    ) -> io::Result<()> {
        if cfg.trust.pay_to.is_none() {
            crate::template::check_template_body_v1(block).map_err(io::Error::other)?;
        }
        let capture = digest(CAPTURE_DOMAIN, &mounted.material);
        self.check_capture(mounted.attempt_id, capture)?;
        // The first capture may have created the material directory itself.
        File::open(self.dir.parent().unwrap())?.sync_all()?;
        let body = serde_json::to_vec(&SubmissionV1 {
            checkpoint: checkpoint(cfg),
            template_digest: template.digest,
            facts: template.observation.facts.clone(),
            capture,
            block: RpcRawBlock::from(block),
        })?;
        if body.len() as u64 > MAX_RECORD {
            return Err(io::Error::other("submission too large to recover"));
        }
        let path = self.dir.join(block.header.hash.to_string());
        let tmp = self.dir.join(".install.tmp");
        // Only the lock holder writes this name. Leftovers never reached the relay.
        if tmp.try_exists()? {
            fs::remove_file(&tmp)?;
        }
        let mut file = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        file.write_all(digest(RECORD_DOMAIN, &body).as_byte_slice())?;
        file.write_all(&body)?;
        file.sync_all()?;
        fs::hard_link(&tmp, path)?;
        fs::remove_file(tmp)?;
        File::open(&self.dir)?.sync_all()
    }

    pub(super) fn remove(&self, hash: Hash64) -> io::Result<()> {
        fs::remove_file(self.dir.join(hash.to_string()))?;
        File::open(&self.dir)?.sync_all()
    }

    /// All or nothing. No signing, RPC, inference or relay on load.
    pub fn recover(self, cfg: &MinerConfig, journal_matches: impl Fn(Hash64, Hash64) -> bool) -> Result<MinerState, String> {
        let mut state = MinerState::default();
        for entry in fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_name() == ".install.tmp" {
                continue;
            }
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                return Err("unexpected submission entry".into());
            }
            let mut file = File::open(entry.path()).map_err(|e| e.to_string())?;
            let mut checksum = [0; 64];
            file.read_exact(&mut checksum).map_err(|e| e.to_string())?;
            let mut bytes = Vec::new();
            file.take(MAX_RECORD + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() as u64 > MAX_RECORD || digest(RECORD_DOMAIN, &bytes) != Hash64::from_bytes(checksum) {
                return Err("damaged submission".into());
            }
            let row: SubmissionV1 = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if row.checkpoint != checkpoint(cfg) || row.checkpoint.0 != cfg.attempt.network_id {
                return Err("submission belongs to a different checkpoint or network".into());
            }
            let block = Block::try_from(row.block).map_err(|e| e.to_string())?;
            crate::template::check_template_body_v1(&block).map_err(str::to_string)?;
            let hdr = &block.header;
            if self.dir.join(hdr.hash.to_string()) != entry.path()
                || cfg.trust.pay_to.as_ref().is_some_and(|pay| crate::template::template_pays_v1(&block).as_ref() != Some(pay))
            {
                return Err("submission block identity or reward script mismatch".into());
            }
            let wire = &hdr.palw_commitment;
            let base = if PalwAttemptMaterialEnvelopeV3::is_carriage(wire) {
                let env = PalwAttemptMaterialEnvelopeV3::decode_wire(wire)?;
                env.verify_seal(verify_ready_signature_v3)?;
                env.base
            } else {
                PalwAttemptEnvelopeV2::decode_wire(wire).map_err(|e| e.to_string())?
            };
            base.validate_stateless_v2(cfg.attempt.network_domain, pre_pow_hash_64(hdr), hdr.timestamp, hdr.nonce)
                .map_err(|e| e.to_string())?;
            base.validate_signature_v2(verify_ready_signature_v3).map_err(|e| e.to_string())?;
            let a = &base.attempt;
            let id = attempt_id_v2(a);
            let facts = row.facts;
            if !kaspa_consensus_core::pow_layer0::is_palw_attempt_algo_id(hdr.pow_algo_id)
                || a.executor_bond != cfg.attempt.bond
                || a.executor_pubkey != cfg.template.held_pubkey
                || a.operator_id != cfg.attempt.operator_id
                || a.class_id != cfg.class_id
                || a.artifact_root != cfg.template.held_artifact_root
                || facts.class_id != a.class_id
                || facts.artifact_root != a.artifact_root
                || facts.bond_pubkey != a.executor_pubkey
                || facts.pwu != a.pwu
                || !facts.not_ready_reason.is_empty()
                || !journal_matches(a.challenge, id)
            {
                return Err("submission owner, facts or signing journal mismatch".into());
            }
            self.check_capture(id, row.capture).map_err(|e| e.to_string())?;
            let observation = template_observation_v1("", &cfg.attempt.network_id, hdr, facts);
            if crate::template::template_digest_v1(&observation) != row.template_digest {
                return Err("submission template digest mismatch".into());
            }
            let original = AcceptedTemplate {
                digest: row.template_digest,
                chain_point: observation.facts.chain_point,
                daa_score: hdr.daa_score,
                agreeing: Vec::new(),
                observation,
            };
            state.unconfirmed.insert(hdr.hash);
            if state.positions.insert(a.challenge, (id, block, original)).is_some() {
                return Err("multiple stored blocks at one challenge".into());
            }
        }
        state.store = Some(self);
        Ok(state)
    }
}

impl MinerState {
    /// Resume after the greatest retained bucket at the same pre-PoW position.
    pub(super) fn resume_draw(&mut self, header: &Header) {
        let pre = pre_pow_hash_64(header);
        let next = self
            .positions
            .values()
            .filter(|(_, block, _)| pre_pow_hash_64(&block.header) == pre)
            .map(|(_, block, _)| palw_nonce_bucket_v1(block.header.nonce) + 1)
            .max();
        if let Some(next) = next {
            let cursor = self.cursor.filter(|(at, _)| *at == pre).map_or(0, |(_, n)| n);
            self.cursor = Some((pre, next.max(cursor)));
        }
    }

    pub fn pending_blocks(&self) -> impl Iterator<Item = (Hash64, Hash64, u64)> + '_ {
        self.positions
            .values()
            .filter(|(_, b, _)| self.unconfirmed.contains(&b.header.hash))
            .map(|(id, b, _)| (b.header.hash, *id, b.header.daa_score))
    }

    /// A block-depth observation alone cannot close an open claim.
    pub fn finish_tracking(
        &mut self,
        tracker: &BlockTracker,
        attempt_id: Hash64,
        claims: &[crate::track::TrackState],
        peers: usize,
    ) -> io::Result<bool> {
        use crate::track::TrackState;
        if !matches!(tracker.state(), BlockState::Settled { .. })
            || claims.len() != peers
            || peers < tracker.min_agree
            || !matches!(claims.first(), Some(TrackState::Final { .. } | TrackState::Void { .. }))
            || !claims.windows(2).all(|pair| pair[0] == pair[1])
        {
            return Ok(false);
        }
        let hash = tracker.block_hash;
        let Some(challenge) = self
            .positions
            .iter()
            .find(|(_, (id, b, _))| {
                *id == attempt_id && b.header.hash == hash && tracker.state() == &(BlockState::Settled { daa: b.header.daa_score })
            })
            .map(|(k, _)| *k)
        else {
            return Ok(false);
        };
        if let Some(store) = &self.store {
            store.remove(hash)?;
        }
        self.unconfirmed.remove(&hash);
        self.positions.remove(&challenge);
        Ok(true)
    }
}
