//! RFC-0009 §7.1. A relay has no transaction key. Only the three funded
//! members travel between operator-provisioned spools. The receiver derives
//! authority from its own selected state, never from the sender's parent.
use super::*;
use kaspa_consensus_core::{
    api::ConsensusApi, palw_fast_worker_v1::minimal_review::FinalWorkV1, palw_tb1::qf1_work_carrier::FinalPacketTerms,
};
use misaka_palw_remote::tb1_exposure::successor_dealer::common::retain_once;
use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const CONFIG_LIMIT: u64 = 16384;
const MAX_SENDS: u8 = 5;
const SCAN: usize = 16;

fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        value => value?,
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(invalid("invalid relay record"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(invalid("relay record changed"));
    }
    Ok(Some(bytes))
}
fn directory(path: &Path) -> bool {
    path.is_absolute() && path.is_dir() && path.canonicalize().is_ok_and(|v| v == path)
}
fn filename(policy: Hash64, claim: Hash64) -> String {
    // Two hex Hash64 values would exceed NAME_MAX.
    format!("final-{}.json", hash_pair(policy, claim))
}
fn hash_pair(a: Hash64, b: Hash64) -> Hash64 {
    let mut state = blake2b_simd::State::new();
    state.update(a.as_byte_slice()).update(b.as_byte_slice());
    Hash64::from_bytes(*state.finalize().as_array())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Destinations {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    payer_policy: Hash64,
    directories: Vec<PathBuf>,
}

#[derive(serde::Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Replica {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    payer_policy: Hash64,
    group_id: Hash64,
    terms: FinalPacketTerms,
    transactions: Vec<kaspa_rpc_core::RpcTransaction>,
}

/// Called only after the immutable original is durable. A failed secondary
/// does not prevent publication by the primary or another healthy secondary.
pub(crate) fn replicate(
    root: &Path,
    genesis: Hash64,
    profile: Hash64,
    policy: Hash64,
    group: Hash64,
    terms: FinalPacketTerms,
    txs: &[Transaction],
) -> io::Result<()> {
    let Some(raw) = read(&root.join("resident-final-replicas-v1.json"), CONFIG_LIMIT)? else { return Ok(()) };
    let cfg: Destinations = serde_json::from_slice(&raw)?;
    if (cfg.version, cfg.genesis, cfg.profile, cfg.payer_policy) != (1, genesis, profile, policy)
        || !(2..=8).contains(&cfg.directories.len())
        || !cfg.directories.iter().enumerate().all(|(i, path)| path.is_absolute() && !cfg.directories[..i].contains(path))
    {
        return Err(invalid("invalid resident Final replication authority"));
    }
    terms.check_group(txs).map_err(invalid)?;
    let bytes = serde_json::to_vec(&Replica {
        version: 1,
        genesis,
        profile,
        payer_policy: policy,
        group_id: group,
        terms,
        transactions: txs.iter().map(kaspa_rpc_core::RpcTransaction::from).collect(),
    })?;
    if bytes.len() > 64 << 20 {
        return Err(invalid("oversize Final replica"));
    }
    let name = filename(policy, terms.claim);
    let owner = root.canonicalize()?;
    let mut failed = false;
    for dir in cfg.directories {
        if !directory(&dir) || dir == owner || retain_once(&dir, &name, &bytes).is_err() {
            failed = true;
        }
    }
    if failed {
        return Err(io::Error::other("one or more Final replica directories unavailable or conflicting"));
    }
    Ok(())
}

#[derive(Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Authority {
    version: u16,
    genesis: Hash64,
    profile: Hash64,
    payer_policy: Hash64,
    payer: Hash64,
    inbox: PathBuf,
    journal: PathBuf,
    max_sends: u8,
}

impl Authority {
    fn load(path: &Path) -> io::Result<Self> {
        let raw = read(path, CONFIG_LIMIT)?.ok_or_else(|| invalid("Final relay authority missing"))?;
        let a: Self = serde_json::from_slice(&raw)?;
        if a.version != 1
            || !(1..=MAX_SENDS).contains(&a.max_sends)
            || [a.genesis, a.profile, a.payer_policy, a.payer].contains(&Hash64::default())
            || !directory(&a.inbox)
            || !directory(&a.journal)
            || a.inbox == a.journal
        {
            return Err(invalid("invalid Final relay scope"));
        }
        Ok(a)
    }
    fn check(&self, params: &Params, daa: u64) -> bool {
        params.genesis.hash == self.genesis && params.palw_fast_final600_at(daa).is_some_and(|p| p.id() == self.profile)
    }
}

impl Replica {
    fn bind(
        self,
        a: &Authority,
        work: &FinalWorkV1,
        daa: u64,
        owner: impl Fn(kaspa_consensus_core::tx::TransactionOutpoint) -> Option<Hash64>,
    ) -> io::Result<LocalMad2> {
        if (self.version, self.genesis, self.profile, self.payer_policy) != (1, a.genesis, a.profile, a.payer_policy)
            || self.terms != work.terms
            || work.claim != self.terms.claim
            || work.candidate_daa != daa
            || daa >= self.terms.deadline_exclusive
            || self.terms.deadline_exclusive == u64::MAX
            || self.transactions.len() != 3
        {
            return Err(invalid("Final replica is outside selected contract"));
        }
        let group = borsh::to_vec(&(
            b"MISAKA/resident-mining-group/v2".as_slice(),
            a.payer_policy,
            1u8,
            work.claim,
            work.lease,
            work.payloads.as_slice(),
        ))?;
        if self.group_id != Hash64::from_bytes(*blake2b_simd::blake2b(&group).as_array()) {
            return Err(invalid("Final group ID differs from current lease or disclosure"));
        }
        let txs = self
            .transactions
            .into_iter()
            .map(Transaction::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| io::Error::other(e.to_string()))?;
        self.terms.check_group(&txs).map_err(invalid)?;
        let mut points = std::collections::HashSet::new();
        for (tx, payload) in txs.iter().zip(&work.payloads) {
            let [input] = tx.inputs.as_slice() else { return Err(invalid("wrong Final input count")) };
            if !tx.id_is_current()
                || &tx.payload != payload
                || input.signature_script.is_empty()
                || !points.insert(input.previous_outpoint)
                || owner(input.previous_outpoint) != Some(a.payer)
            {
                return Err(invalid("Final has missing, changed or unauthorized inputs"));
            }
        }
        Ok(LocalMad2 {
            parent: work.parent,
            reviewed_parent: work.parent,
            deadline: self.terms.deadline_exclusive,
            commitment: self.terms.marker,
            native_marker: false,
            resident_final: true,
            transactions: txs,
        })
    }
}

#[derive(Clone)]
pub(super) struct Guard {
    config: PathBuf,
    authority: Authority,
    claim: Hash64,
    digest: blake2b_simd::Hash,
}
impl Guard {
    fn journal(&self) -> PathBuf {
        // Names are independent of paths, P2 parent and RPC serialization.
        self.authority.journal.join(filename(self.authority.genesis, self.claim))
    }

    fn source(&self) -> PathBuf {
        self.authority.inbox.join(filename(self.authority.payer_policy, self.claim))
    }

    fn available(&self, parent: Hash64) -> io::Result<Option<PathBuf>> {
        let mut slot = None;
        for index in 0..MAX_SENDS {
            let path = self.journal().with_extension(format!("relay-{index}"));
            match read(&path, 193)? {
                None => {
                    if slot.is_none() && index < self.authority.max_sends {
                        slot = Some(path);
                    }
                }
                Some(raw) => {
                    if raw.len() != 193
                        || raw[192] != self.authority.max_sends
                        || &raw[..64] != self.digest.as_bytes()
                        || slot.is_some()
                        || index >= self.authority.max_sends
                    {
                        return Err(invalid("inconsistent Final relay journal"));
                    }
                    if &raw[64..128] == parent.as_byte_slice() {
                        return Ok(None);
                    }
                }
            }
        }
        Ok(slot)
    }

    pub(super) fn reserve(&self, parent: Hash64, child: Hash64) -> io::Result<()> {
        let slot = self.available(parent)?.ok_or_else(|| invalid("Final relay budget exhausted for this parent"))?;
        // A torn record consumes authority. Never truncate, roll back or
        // infer delivery from this record, even after a rejected candidate.
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(slot)?;
        f.write_all(self.digest.as_bytes())?;
        f.write_all(parent.as_byte_slice())?;
        f.write_all(child.as_byte_slice())?;
        f.write_all(&[self.authority.max_sends])?;
        f.sync_all()?;
        fs::File::open(&self.authority.journal)?.sync_all()
    }

    fn bind(&self, native: &dyn ConsensusApi, parent: Hash64, daa: u64, raw: &[u8]) -> io::Result<Option<LocalMad2>> {
        let Some(work) = native.palw_minimal_final_payloads_v1(parent, self.claim)? else { return Ok(None) };
        if work.parent != parent || work.claim != self.claim || work.candidate_daa != daa {
            return Ok(None);
        }
        let packet = serde_json::from_slice::<Replica>(raw)?.bind(&self.authority, &work, daa, |point| {
            let utxo = native.get_virtual_utxo_entry(point)?;
            kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&utxo.script_public_key)
        })?;
        Ok(Some(packet))
    }

    pub(super) async fn current_digest(&self, reader: &PacketReader, daa: u64) -> io::Result<Option<blake2b_simd::Hash>> {
        let guard = self.clone();
        reader
            .inspect_packet(&self.source(), daa, move |raw, _, _| {
                Ok((Authority::load(&guard.config)? == guard.authority).then(|| blake2b_simd::blake2b(raw)))
            })
            .await
    }
}

pub(super) struct Reader {
    path: PathBuf,
    cursor: Mutex<Option<Hash64>>,
    turn: AtomicBool,
}

impl Reader {
    pub(super) fn configured() -> Option<Arc<Self>> {
        let path = PathBuf::from(std::env::var_os("MISAKA_HEARTBEAT_FINAL_RELAY")?);
        Some(Arc::new(Self { path, cursor: Mutex::new(None), turn: AtomicBool::new(false) }))
    }
    pub(super) fn first(&self) -> bool {
        self.turn.fetch_xor(true, Ordering::Relaxed)
    }

    fn next(&self, params: &Params, native: &dyn ConsensusApi, parent: Hash64, daa: u64) -> io::Result<Option<(Guard, LocalMad2)>> {
        let a = Authority::load(&self.path)?;
        if !a.check(params, daa) {
            return Ok(None);
        }
        let mut cursor = self.cursor.lock().map_err(|_| invalid("Final relay cursor unavailable"))?;
        let (page, next) = native.palw_qf1_live_original_page(parent, *cursor)?;
        let mut examined = 0;
        for (index, &(claim, _)) in page.iter().take(SCAN).enumerate() {
            *cursor = if index + 1 == page.len() { next } else { Some(claim) };
            let path = a.inbox.join(filename(a.payer_policy, claim));
            // Do not enumerate the inbox. Only selected live Claims may cause
            // reads, and one corrupt or blocked group cannot pin the cursor.
            let raw = match LocalMad2::read_bytes(&path, params, daa) {
                Ok(Some(raw)) => raw,
                Ok(None) => continue,
                Err(e) => {
                    kaspa_core::warn!("Final replica unavailable for {claim}: {e}");
                    continue;
                }
            };
            let guard = Guard { config: self.path.clone(), authority: a.clone(), claim, digest: blake2b_simd::blake2b(&raw) };
            let checked = guard.available(parent).and_then(|slot| {
                if slot.is_none() {
                    return Ok(None);
                }
                guard.bind(native, parent, daa, &raw)
            });
            match checked {
                Ok(Some(packet)) => return Ok(Some((guard, packet))),
                Ok(None) => (),
                Err(e) => kaspa_core::warn!("Final relay deferred for {claim}: {e}"),
            }
            examined += 1;
            if examined == 2 {
                break;
            }
        }
        if page.is_empty() {
            *cursor = next;
        }
        Ok(None)
    }
}

impl super::super::PalwHeartbeatMinerService {
    pub(super) async fn relay_candidate(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        ordinary: &BlockTemplate,
        miner_data: kaspa_consensus_core::coinbase::MinerData,
        reader: Arc<Reader>,
    ) -> Result<Option<(BlockTemplate, u64, Option<Publication>)>, String> {
        let Some(epoch) = stable_epoch(session).await else { return Ok(None) };
        let parent = ordinary.selected_parent_hash;
        let daa = ordinary.block.header.daa_score;
        let config = self.flow_context.config.clone();
        let Ok(permit) = self.packet_reader.slot.clone().try_acquire_owned() else { return Ok(None) };
        let found = session
            .clone()
            .spawn_blocking(move |native| {
                let _permit = permit;
                reader.next(&config.params, native, parent, daa)
            })
            .await
            .map_err(|e| e.to_string())?;
        let Some((guard, packet)) = found else { return Ok(None) };
        let path = guard.journal();
        let Some((block, earliest)) = self.local_mad2_candidate(session, ordinary, miner_data, &path, &packet).await? else {
            return Ok(None);
        };
        Ok(Some((block, earliest, Some(Publication { path, digest: guard.digest, epoch, first: None, relay: Some(guard) }))))
    }
}

impl Publication {
    pub(in crate::palw_heartbeat_miner) async fn matches_template(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        reader: &PacketReader,
        template: &BlockTemplate,
    ) -> io::Result<bool> {
        let daa = template.block.header.daa_score;
        let Some(guard) = &self.relay else {
            return Ok(reader.reread(&self.path, daa).await?.is_some_and(|packet| packet.matches(template)));
        };
        let parent = template.selected_parent_hash;
        let config = reader.config.clone();
        let guard = guard.clone();
        let permit = reader.slot.clone().acquire_owned().await.map_err(io::Error::other)?;
        let packet = session
            .clone()
            .spawn_blocking(move |native| {
                let _permit = permit;
                let Some(raw) = LocalMad2::read_bytes(&guard.source(), &config.params, daa)? else { return Ok(None) };
                if guard.available(parent)?.is_none()
                    || Authority::load(&guard.config)? != guard.authority
                    || blake2b_simd::blake2b(&raw) != guard.digest
                {
                    return Ok(None);
                }
                guard.bind(native, parent, daa, &raw)
            })
            .await?;
        Ok(packet.is_some_and(|p| p.matches(template)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_tb1::qf1_work_carrier::{FINAL_TAG, TAG},
        tx::{TransactionInput, TransactionOutpoint},
    };
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn grant(root: &Path) -> Authority {
        for dir in ["in", "other", "state"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        Authority {
            version: 1,
            genesis: h(1),
            profile: h(2),
            payer_policy: h(3),
            payer: h(4),
            inbox: root.join("in"),
            journal: root.join("state"),
            max_sends: 2,
        }
    }
    fn sample(a: &Authority) -> (FinalWorkV1, Hash64, Vec<Transaction>) {
        let job = Moe2AwardReference { claim: h(5), attempt: [4; 32], close: h(6), slot: 1, reservation: h(7) };
        let work = FinalWorkV1 {
            claim: job.claim,
            offer: h(8),
            lease: h(9),
            parent: h(10),
            candidate_daa: 19,
            terms: FinalPacketTerms { claim: job.claim, marker: h(11), deadline_exclusive: 20 },
            payloads: [FINAL_TAG.to_vec(), job.encode().to_vec(), [TAG.as_slice(), &[1]].concat()],
        };
        let payloads = work.payloads.to_vec();
        let raw =
            borsh::to_vec(&(b"MISAKA/resident-mining-group/v2".as_slice(), a.payer_policy, 1u8, work.claim, work.lease, &payloads))
                .unwrap();
        let id = Hash64::from_bytes(*blake2b_simd::blake2b(&raw).as_array());
        let txs = payloads
            .into_iter()
            .enumerate()
            .map(|(index, payload)| {
                let input = TransactionInput::new(TransactionOutpoint::new(h(12), index as u32), vec![4], 0, 0);
                Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
            })
            .collect();
        (work, id, txs)
    }

    #[test]
    fn durable_copies_require_exact_native_work_and_live_payer() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let a = grant(&root);
        let (mut work, id, txs) = sample(&a);
        let dirs = [a.inbox.clone(), root.join("other")];
        let cfg =
            serde_json::json!({"version":1,"genesis":a.genesis,"profile":a.profile,"payerPolicy":a.payer_policy,"directories":dirs});
        fs::write(root.join("resident-final-replicas-v1.json"), serde_json::to_vec(&cfg).unwrap()).unwrap();
        let publish = |txs: &[Transaction]| replicate(&root, a.genesis, a.profile, a.payer_policy, id, work.terms, txs);
        publish(&txs).unwrap();
        publish(&txs).unwrap();
        let file = filename(a.payer_policy, work.claim);
        let raw = fs::read(dirs[0].join(&file)).unwrap();
        assert_eq!(fs::read(dirs[1].join(&file)).unwrap(), raw);
        let mut changed = txs.clone();
        changed[2].inputs[0].signature_script.push(8);
        changed[2].finalize();
        assert!(publish(&changed).is_err());
        assert_eq!(fs::read(dirs[0].join(&file)).unwrap(), raw);
        let load = || serde_json::from_slice::<Replica>(&raw).unwrap();
        let packet = load().bind(&a, &work, 19, |_| Some(a.payer)).unwrap();
        assert!(packet.exact_carriers(&txs));
        assert!(!packet.exact_carriers(&changed));
        assert!(load().bind(&a, &work, 19, |_| None).is_err());
        assert!(load().bind(&a, &work, 19, |_| Some(h(30))).is_err());
        work.parent = h(31);
        assert_eq!(load().bind(&a, &work, 19, |_| Some(a.payer)).unwrap().parent, work.parent);
        work.lease = h(32);
        assert!(load().bind(&a, &work, 19, |_| Some(a.payer)).is_err());
        work.lease = h(9);
        work.candidate_daa = 20;
        assert!(load().bind(&a, &work, 20, |_| Some(a.payer)).is_err());
    }

    #[test]
    fn restart_never_resets_attempt_limit_or_replaces_signed_members() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let authority = grant(&root);
        let reopen = |claim, bytes: &[u8]| Guard {
            config: root.join("auth"),
            authority: authority.clone(),
            claim,
            digest: blake2b_simd::blake2b(bytes),
        };
        reopen(h(1), b"a").reserve(h(7), h(8)).unwrap();
        assert!(reopen(h(1), b"a").reserve(h(7), h(9)).is_err());
        let mut changed = reopen(h(1), b"a");
        changed.authority.max_sends += 1;
        assert!(changed.reserve(h(10), h(11)).is_err());
        assert!(reopen(h(1), b"b").reserve(h(10), h(11)).is_err());
        reopen(h(1), b"a").reserve(h(10), h(11)).unwrap();
        assert!(reopen(h(1), b"a").reserve(h(12), h(13)).is_err());
        reopen(h(2), b"x").reserve(h(7), h(8)).unwrap();
        let other = reopen(h(3), b"x");
        fs::write(other.journal().with_extension("relay-1"), [0; 12]).unwrap();
        assert!(other.reserve(h(10), h(11)).is_err());
    }

    #[test]
    fn concurrent_operators_cannot_charge_the_same_parent_twice() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let guard = Guard { config: root.join("auth"), authority: grant(&root), claim: h(1), digest: blake2b_simd::blake2b(b"same") };
        let workers: Vec<_> = (1..=6)
            .map(|n| {
                let guard = guard.clone();
                std::thread::spawn(move || guard.reserve(h(21), h(n)).is_ok())
            })
            .collect();
        assert_eq!(workers.into_iter().map(|w| w.join().unwrap()).filter(|v| *v).count(), 1);
        assert!(guard.reserve(h(22), h(9)).is_ok());
    }
}
