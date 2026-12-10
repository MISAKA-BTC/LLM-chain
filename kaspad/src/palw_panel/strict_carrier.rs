//! Opt-in local lifecycle expenditure. Signed history survives reorg and node restarts.
use kaspa_consensus_core::{
    Hash64,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_pq_validator_core::palw_carrier::{PreparedFeeCarrier, verify_retained_fee_carrier};
use libcrux_ml_dsa::ml_dsa_87;
#[cfg(unix)]
use misaka_palw_remote::tb1_exposure::successor_dealer::common::retain_once;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

#[cfg(not(unix))]
fn retain_once(_: &Path, _: &str, _: &[u8]) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "strict carrier requires durable Unix journal support"))
}

/// Source selection is coinbase metadata. A source-only producer has no lifecycle debit authority.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    SourceRequestsOnly,
    /// Keyed BLAKE2b-512 of the complete Borsh lifecycle payload (version and object).
    LifecyclePayloads(Vec<Hash64>),
}

fn payload_hash(payload: &[u8]) -> Hash64 {
    kaspa_hashes::blake2b_512_keyed(b"PALW-STRICT-LIFECYCLE-01", payload)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    purpose: Purpose,
    genesis: Hash64,
    original: TransactionOutpoint,
    not_before_daa: u64,
    expires_daa: u64,
    maximum_transactions: u32,
    maximum_fee_sompi: u64,
    maximum_total_fee_sompi: u64,
}

fn read(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result.map_err(|e| e.to_string())?,
    };
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("strict carrier record is not a regular file".into());
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() > limit {
        return Err("oversized strict carrier record".into());
    }
    Ok(Some(data))
}

struct Receipt {
    input: TransactionOutpoint,
    id: Hash64,
    change: u64,
    packet: Hash64,
}

fn packet_hash(bytes: &[u8]) -> Hash64 {
    kaspa_hashes::blake2b_512_keyed(b"PALW-STRICT-CARRIER-01", bytes)
}

impl Receipt {
    fn new(tx: &Transaction, bytes: &[u8]) -> Self {
        Self { input: tx.inputs[0].previous_outpoint, id: tx.id(), change: tx.outputs[0].value, packet: packet_hash(bytes) }
    }
}

pub(super) struct Ledger {
    policy: Policy,
    root: PathBuf,
    // All entries were signature-verified when restored. The UTXO index decides which, if any,
    // needs its identical transaction relayed again after a reorg.
    signed: Vec<Receipt>,
    total: u64,
}

impl Ledger {
    pub(super) fn open(
        state: &Path,
        path: Option<&str>,
        original: Option<&str>,
        genesis: Hash64,
        key: Option<&ml_dsa_87::MLDSA87KeyPair>,
    ) -> Result<Option<Self>, String> {
        let root = state.join("strict-carrier-v1");
        let Some(path) = path else {
            if root.try_exists().map_err(|e| e.to_string())? {
                return Err("retained strict carrier authority requires its original policy".into());
            }
            return Ok(None);
        };
        let policy: Policy = serde_json::from_slice(&read(Path::new(path), 8192)?.ok_or("missing strict carrier policy")?)
            .map_err(|e| e.to_string())?;
        let permitted_limits = match &policy.purpose {
            Purpose::SourceRequestsOnly => {
                policy.maximum_transactions == 0 && policy.maximum_fee_sompi == 0 && policy.maximum_total_fee_sompi == 0
            }
            Purpose::LifecyclePayloads(payloads) => {
                !payloads.is_empty()
                    && (1..=4096).contains(&policy.maximum_transactions)
                    && policy.maximum_fee_sompi > 0
                    && policy.maximum_total_fee_sompi >= policy.maximum_fee_sompi
                    && policy.maximum_total_fee_sompi < u64::MAX
            }
        };
        let key = key.ok_or("strict carrier requires its payer key")?;
        if super::super::palw_producer::parse_outpoint(original.ok_or("missing original strict fee outpoint")?)? != policy.original
            || policy.genesis != genesis
            || policy.not_before_daa >= policy.expires_daa
            || policy.expires_daa == u64::MAX
            || !permitted_limits
        {
            return Err("invalid finite carrier policy or different configured genesis/original".into());
        }
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        File::open(state).and_then(|d| d.sync_all()).map_err(|e| e.to_string())?;
        let pinned = serde_json::to_vec(&policy).map_err(|e| e.to_string())?;
        retain_once(&root, "policy.json", &pinned).map_err(|e| e.to_string())?;
        retain_once(&root, "payer.pub", key.verification_key.as_ref()).map_err(|e| e.to_string())?;
        let mut ledger = Self { policy, root, signed: vec![], total: 0 };
        let mut missing = false;
        for index in 0..ledger.policy.maximum_transactions {
            let intent = read(&ledger.root.join(format!("{index}.intent")), 4 << 20)?;
            let signed = read(&ledger.root.join(format!("{index}.signed")), 4 << 20)?;
            let Some(bytes) = intent else {
                if signed.is_some() {
                    return Err("strict signed carrier has no intent".into());
                }
                missing = true;
                continue;
            };
            if missing {
                return Err("gap in strict carrier lineage".into());
            }
            let (unsigned, entry): (Transaction, UtxoEntry) = borsh::from_slice(&bytes).map_err(|e| e.to_string())?;
            let fee = ledger.check(&unsigned, &entry, &key.verification_key)?;
            if let Some(bytes) = signed {
                let mut tx: Transaction = borsh::from_slice(&bytes).map_err(|e| e.to_string())?;
                let cached = tx.id();
                tx.finalize();
                if cached != tx.id() {
                    return Err("strict carrier signed identity mismatch".into());
                }
                verify_retained_fee_carrier(unsigned, entry, &key.verification_key, &tx)?;
                ledger.total += fee;
                ledger.signed.push(Receipt::new(&tx, &bytes));
            } else {
                // Only this same unsigned envelope can resume the pending action.
                missing = true;
            }
        }
        Ok(Some(ledger))
    }

    fn tip(&self) -> TransactionOutpoint {
        self.signed.last().map_or(self.policy.original, |tx| TransactionOutpoint::new(tx.id, 0))
    }
    pub(super) fn active(&self, daa: u64) -> bool {
        (self.policy.not_before_daa..self.policy.expires_daa).contains(&daa)
    }
    pub(super) fn next(&self, daa: u64) -> Option<TransactionOutpoint> {
        (self.active(daa)
            && self.signed.len() < self.policy.maximum_transactions as usize
            && self.total < self.policy.maximum_total_fee_sompi)
            .then(|| self.tip())
    }
    pub(super) fn permits_relay(&self, tx: &Transaction, daa: u64) -> Result<bool, String> {
        if !self.active(daa) {
            return Ok(false);
        }
        let Some(saved) = self.signed.iter().find(|saved| saved.id == tx.id()) else {
            return Ok(false);
        };
        Ok(saved.packet == packet_hash(&borsh::to_vec(tx).map_err(|e| e.to_string())?))
    }
    pub(super) fn restored_input(&self, daa: u64, available: impl Fn(TransactionOutpoint) -> bool) -> Option<TransactionOutpoint> {
        self.active(daa).then(|| self.signed.iter().map(|r| r.input).find(|p| available(*p))).flatten()
    }
    fn replay(&self, daa: u64, available: impl Fn(TransactionOutpoint) -> bool) -> Option<Transaction> {
        if !self.active(daa) {
            return None;
        }
        let (index, receipt) = self.signed.iter().enumerate().find(|(_, r)| available(r.input))?;
        let bytes = read(&self.root.join(format!("{index}.signed")), 4 << 20).ok()??;
        if packet_hash(&bytes) != receipt.packet {
            return None;
        }
        borsh::from_slice(&bytes).ok()
    }
    fn check(&self, tx: &Transaction, entry: &UtxoEntry, key: &ml_dsa_87::MLDSA87VerificationKey) -> Result<u64, String> {
        if !matches!(&self.policy.purpose, Purpose::LifecyclePayloads(hashes) if hashes.contains(&payload_hash(&tx.payload))) {
            return Err("strict carrier purpose does not authorize this lifecycle object".into());
        }
        let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(key.as_ref()).as_bytes(),
        );
        if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.inputs.len() != 1
            || tx.inputs[0].previous_outpoint != self.tip()
            || !tx.inputs[0].signature_script.is_empty()
            || tx.outputs.len() != 1
            || tx.outputs[0].script_public_key != script
            || entry.script_public_key != script
            || tx.outputs[0].value == 0
            || self.signed.last().is_some_and(|last| last.change != entry.amount)
        {
            return Err("strict carrier requires its original or verified change, and only change to its payer".into());
        }
        let fee = entry.amount.checked_sub(tx.outputs[0].value).ok_or("negative strict fee")?;
        if fee == 0
            || fee > self.policy.maximum_fee_sompi
            || self.total.checked_add(fee).is_none_or(|n| n > self.policy.maximum_total_fee_sompi)
        {
            return Err("strict carrier fee exceeds finite authority".into());
        }
        Ok(fee)
    }
    pub(super) fn sign(
        &mut self,
        key: &ml_dsa_87::MLDSA87KeyPair,
        entry: &UtxoEntry,
        prepared: &PreparedFeeCarrier,
        authorize: impl Fn() -> Result<u64, String>,
    ) -> Result<Transaction, String> {
        // A previously signed packet can only be returned to the current normal submission
        // site for the identical authorized operation. That site rechecks its own admission guard.
        let requested = prepared.unsigned_transaction();
        let input = requested.inputs.first().ok_or("strict carrier missing fee input")?.previous_outpoint;
        if self.signed.iter().any(|r| r.input == input) {
            let saved = self.replay(authorize()?, |p| p == input).ok_or("strict carrier cannot restore its signed packet")?;
            verify_retained_fee_carrier(requested.clone(), entry.clone(), &key.verification_key, &saved)?;
            return Ok(saved);
        }
        let validate = |ledger: &Self| -> Result<(), String> {
            if ledger.next(authorize()?) != Some(prepared.unsigned_transaction().inputs[0].previous_outpoint) {
                return Err("strict carrier lineage or authorization interval exhausted".into());
            }
            Ok(())
        };
        let tx = prepared.unsigned_transaction();
        let fee = self.check(tx, entry, &key.verification_key)?;
        validate(self)?;
        let i = self.signed.len();
        let intent = borsh::to_vec(&(tx, entry)).map_err(|e| e.to_string())?;
        if intent.len() > 3 << 20 {
            return Err("strict carrier intent exceeds journal bound".into());
        }
        retain_once(&self.root, &format!("{i}.intent"), &intent).map_err(|e| e.to_string())?;
        validate(self)?;
        let signed = prepared.sign(key)?;
        let bytes = borsh::to_vec(&signed).map_err(|e| e.to_string())?;
        retain_once(&self.root, &format!("{i}.signed"), &bytes).map_err(|e| e.to_string())?;
        self.signed.push(Receipt::new(&signed, &bytes));
        self.total += fee;
        Ok(signed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::{Config, params::palw_t12_shipped_params};
    use kaspa_pq_validator_core::palw_carrier::prepare_lifecycle_fee_only;

    #[test]
    fn strict_carrier_only_replays_signed_lineage_and_caps_actual_fees() {
        let dir = tempfile::tempdir().unwrap();
        let genesis = Hash64::from_u64_word(1);
        let coin = TransactionOutpoint::new(Hash64::from_u64_word(2), 0);
        let original = format!("{}:0", coin.transaction_id);
        let key = ml_dsa_87::generate_key_pair([7; 32]);
        let payer = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_ref()).as_bytes(),
        );
        let entry = UtxoEntry::new(20_000_000, payer.clone(), 1, false);
        let config = Config::new(palw_t12_shipped_params());
        let make = |point, entry: &UtxoEntry, payload| {
            prepare_lifecycle_fee_only(&config, &key.verification_key, vec![payload], 0, point, entry).unwrap()
        };
        let first = make(coin, &entry, 1);
        let fee = entry.amount - first.unsigned_transaction().outputs[0].value;
        let path = dir.path().join("grant.json");
        let policy = Policy {
            purpose: Purpose::LifecyclePayloads(vec![payload_hash(&[1]), payload_hash(&[2])]),
            genesis,
            original: coin,
            not_before_daa: 10,
            expires_daa: 20,
            maximum_transactions: 2,
            maximum_fee_sompi: fee,
            maximum_total_fee_sompi: 2 * fee,
        };
        fs::write(&path, serde_json::to_vec(&policy).unwrap()).unwrap();
        let open = || Ledger::open(dir.path(), path.to_str(), Some(&original), genesis, Some(&key)).unwrap().unwrap();
        assert!(Ledger::open(dir.path(), None, None, genesis, None).unwrap().is_none());
        let source_dir = tempfile::tempdir().unwrap();
        let source_file = source_dir.path().join("grant.json");
        let mut source = Policy {
            purpose: Purpose::SourceRequestsOnly,
            maximum_transactions: 0,
            maximum_fee_sompi: 0,
            maximum_total_fee_sompi: 0,
            ..serde_json::from_slice(&fs::read(&path).unwrap()).unwrap()
        };
        let open_source = || Ledger::open(source_dir.path(), source_file.to_str(), Some(&original), genesis, Some(&key));
        fs::write(&source_file, serde_json::to_vec(&source).unwrap()).unwrap();
        let mut sealed = open_source().unwrap().unwrap();
        assert!(sealed.next(12).is_none());
        assert!(sealed.sign(&key, &entry, &first, || Ok(12)).is_err());
        assert!(!sealed.root.join("0.intent").exists());
        source.maximum_transactions = 1;
        fs::write(&source_file, serde_json::to_vec(&source).unwrap()).unwrap();
        assert!(open_source().is_err());
        let mut ledger = open();
        assert!(ledger.sign(&key, &entry, &first, || Ok(9)).is_err());
        assert!(ledger.sign(&key, &entry, &first, || Ok(20)).is_err());
        assert!(ledger.sign(&key, &entry, &make(coin, &entry, 3), || Ok(12)).is_err());
        assert!(!ledger.root.join("0.intent").exists());
        let alien = make(TransactionOutpoint::new(coin.transaction_id, 1), &entry, 1);
        assert!(ledger.sign(&key, &entry, &alien, || Ok(10)).is_err());
        // Crash after intent is durable but before signature storage.
        retain_once(&ledger.root, "0.intent", &borsh::to_vec(&(first.unsigned_transaction(), &entry)).unwrap()).unwrap();
        drop(ledger);
        let mut ledger = open();
        assert!(ledger.sign(&key, &entry, &make(coin, &entry, 2), || Ok(10)).is_err());
        let one = ledger.sign(&key, &entry, &first, || Ok(10)).unwrap();
        drop(ledger);
        let mut ledger = open();
        assert!(Ledger::open(dir.path(), None, None, genesis, None).is_err());
        assert_eq!(ledger.replay(12, |p| p == coin), Some(one.clone()));
        assert!(ledger.permits_relay(&one, 12).unwrap());
        assert!(!ledger.permits_relay(&one, 20).unwrap());
        assert_eq!(ledger.sign(&key, &entry, &first, || Ok(14)).unwrap(), one);
        assert!(ledger.sign(&key, &entry, &make(coin, &entry, 2), || Ok(14)).is_err());
        let point = TransactionOutpoint::new(one.id(), 0);
        let change = UtxoEntry::new(one.outputs[0].value, payer, 11, false);
        let second = make(point, &change, 2);
        let second_fee = change.amount - second.unsigned_transaction().outputs[0].value;
        assert!(ledger.sign(&key, &change, &second, || Err("unconfirmed".into())).is_err());
        ledger.policy.maximum_fee_sompi = second_fee - 1;
        assert!(ledger.sign(&key, &change, &second, || Ok(15)).is_err());
        ledger.policy.maximum_fee_sompi = second_fee;
        ledger.policy.maximum_total_fee_sompi = fee + second_fee - 1;
        assert!(ledger.sign(&key, &change, &second, || Ok(15)).is_err());
        ledger.policy.maximum_total_fee_sompi = fee + second_fee;
        let two = ledger.sign(&key, &change, &second, || Ok(15)).unwrap();
        assert_eq!(ledger.next(15), None);
        assert_eq!(ledger.replay(17, |p| p == point), Some(two));
        assert_eq!(ledger.replay(17, |p| p == coin), Some(one));
        assert!(ledger.replay(20, |_| true).is_none());
    }
}
