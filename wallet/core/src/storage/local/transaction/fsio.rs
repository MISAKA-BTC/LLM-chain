//!
//! Local file system transaction storage (native+NodeJS fs IO).
//!

use crate::encryption::*;
use crate::imports::*;
use crate::storage::TransactionRecord;
use crate::storage::interface::{StorageStream, TransactionRangeResult};
use crate::storage::{Binding, TransactionKind, TransactionRecordStore};
use kaspa_utils::hex::ToHex;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};
use workflow_store::fs;

pub struct Inner {
    known_folders: HashSet<String>,
}

pub struct TransactionStore {
    inner: Arc<Mutex<Inner>>,
    folder: PathBuf,
    name: String,
}

impl TransactionStore {
    pub fn new<P: AsRef<Path>>(folder: P, name: &str) -> TransactionStore {
        TransactionStore {
            inner: Arc::new(Mutex::new(Inner { known_folders: HashSet::default() })),
            folder: fs::resolve_path(folder.as_ref().to_str().unwrap()).expect("transaction store folder is invalid"),
            name: name.to_string(),
        }
    }

    #[inline(always)]
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    fn make_subfolder(&self, binding: &Binding, network_id: &NetworkId) -> String {
        let name = self.name.as_str();
        let binding_hex = binding.to_hex();
        let network_id = network_id.to_string();
        format!("{name}.transactions/{binding_hex}/{network_id}")
    }

    fn make_folder(&self, binding: &Binding, network_id: &NetworkId) -> PathBuf {
        self.folder.join(self.make_subfolder(binding, network_id))
    }

    async fn ensure_folder(&self, binding: &Binding, network_id: &NetworkId) -> Result<PathBuf> {
        let subfolder = self.make_subfolder(binding, network_id);
        let folder = self.folder.join(&subfolder);
        if !self.inner().known_folders.contains(&subfolder) {
            fs::create_dir_all(&folder).await?;
            self.inner().known_folders.insert(subfolder);
        }
        Ok(folder)
    }

    async fn enumerate(&self, binding: &Binding, network_id: &NetworkId) -> Result<VecDeque<TransactionId>> {
        let folder = self.make_folder(binding, network_id);
        let mut transactions = VecDeque::new();
        match fs::readdir(folder, true).await {
            Ok(mut files) => {
                // we reverse the order of the files so that the newest files are first
                files.sort_by_key(|f| {
                    let meta = f.metadata().expect("fsio: missing file metadata");
                    std::cmp::Reverse(meta.created().or_else(|| meta.modified()).unwrap_or_default())
                });

                for file in files {
                    if let Ok(id) = TransactionId::from_hex(file.file_name()) {
                        transactions.push_back(id);
                    } else {
                        log_error!("TransactionStore::enumerate(): filename {:?} is not a hash (foreign file?)", file);
                    }
                }

                Ok(transactions)
            }
            Err(e) => {
                if e.code() == Some("ENOENT") {
                    Err(Error::NoRecordsFound)
                } else {
                    log_info!("TransactionStore::enumerate(): error reading folder: {:?}", e);
                    Err(e.into())
                }
            }
        }
    }
}

#[async_trait]
impl TransactionRecordStore for TransactionStore {
    async fn transaction_id_iter(&self, binding: &Binding, network_id: &NetworkId) -> Result<StorageStream<Arc<TransactionId>>> {
        Ok(Box::pin(TransactionIdStream::try_new(self, binding, network_id).await?))
    }

    async fn transaction_data_iter(&self, binding: &Binding, network_id: &NetworkId) -> Result<StorageStream<Arc<TransactionRecord>>> {
        Ok(Box::pin(TransactionRecordStream::try_new(self, binding, network_id).await?))
    }

    async fn load_single(&self, binding: &Binding, network_id: &NetworkId, id: &TransactionId) -> Result<Arc<TransactionRecord>> {
        let folder = self.make_folder(binding, network_id);
        let path = folder.join(id.to_hex());
        match read(&path, None).await {
            Err(Error::WorkflowStore(err))
                if err.code() == Some("ENOENT")
                    || matches!(&err, workflow_store::error::Error::IoError(e) if e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Err(Error::NoRecordsFound)
            }
            result => result.map(Arc::new),
        }
    }

    async fn load_multiple(
        &self,
        binding: &Binding,
        network_id: &NetworkId,
        ids: &[TransactionId],
    ) -> Result<Vec<Arc<TransactionRecord>>> {
        let folder = self.ensure_folder(binding, network_id).await?;
        let mut transactions = vec![];

        for id in ids {
            let path = folder.join(id.to_hex());
            match read(&path, None).await {
                Ok(tx) => {
                    transactions.push(Arc::new(tx));
                }
                Err(err) => {
                    log_error!("Error loading transaction {id}: {:?}", err);
                }
            }
        }

        Ok(transactions)
    }

    async fn load_range(
        &self,
        binding: &Binding,
        network_id: &NetworkId,
        filter: Option<Vec<TransactionKind>>,
        range: std::ops::Range<usize>,
    ) -> Result<TransactionRangeResult> {
        let folder = self.ensure_folder(binding, network_id).await?;
        let ids = self.enumerate(binding, network_id).await?;
        let mut transactions = vec![];

        let total = if let Some(filter) = filter {
            let mut located = 0;

            for id in ids {
                let path = folder.join(id.to_hex());

                match read(&path, None).await {
                    Ok(tx) => {
                        if filter.contains(&tx.kind()) {
                            if located >= range.start && located < range.end {
                                transactions.push(Arc::new(tx));
                            }

                            located += 1;
                        }
                    }
                    Err(err) => {
                        log_error!("Error loading transaction {id}: {:?}", err);
                    }
                }
            }

            located
        } else {
            let iter = ids.iter().skip(range.start).take(range.len());

            for id in iter {
                let path = folder.join(id.to_hex());
                match read(&path, None).await {
                    Ok(tx) => {
                        transactions.push(Arc::new(tx));
                    }
                    Err(err) => {
                        log_error!("Error loading transaction {id}: {:?}", err);
                    }
                }
            }

            ids.len()
        };

        Ok(TransactionRangeResult { transactions, total: total as u64 })
    }

    async fn store_discovered(&self, record: &TransactionRecord) -> Result<bool> {
        let folder = self.ensure_folder(record.binding(), record.network_id()).await?;
        let data = borsh::to_vec(&Encryptable::from(record.clone()))?;
        insert_new(&folder.join(record.id().to_hex()), &data)
    }

    async fn store(&self, transaction_records: &[&TransactionRecord]) -> Result<()> {
        for tx in transaction_records {
            let folder = self.ensure_folder(tx.binding(), tx.network_id()).await?;
            let filename = folder.join(tx.id().to_hex());
            write(&filename, tx, None, EncryptionKind::XChaCha20Poly1305).await?;
        }

        Ok(())
    }

    async fn remove(&self, binding: &Binding, network_id: &NetworkId, ids: &[&TransactionId]) -> Result<()> {
        let folder = self.ensure_folder(binding, network_id).await?;
        for id in ids {
            let filename = folder.join(id.to_hex());
            fs::remove(&filename).await?;
        }

        Ok(())
    }

    async fn store_transaction_note(
        &self,
        binding: &Binding,
        network_id: &NetworkId,
        id: TransactionId,
        note: Option<String>,
    ) -> Result<()> {
        let folder = self.make_folder(binding, network_id);
        let path = folder.join(id.to_hex());
        let mut transaction = read(&path, None).await?;
        transaction.note = note;
        write(&path, &transaction, None, EncryptionKind::XChaCha20Poly1305).await?;
        Ok(())
    }
    async fn store_transaction_metadata(
        &self,
        binding: &Binding,
        network_id: &NetworkId,
        id: TransactionId,
        metadata: Option<String>,
    ) -> Result<()> {
        let folder = self.make_folder(binding, network_id);
        let path = folder.join(id.to_hex());
        let mut transaction = read(&path, None).await?;
        transaction.metadata = metadata;
        write(&path, &transaction, None, EncryptionKind::XChaCha20Poly1305).await?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct TransactionIdStream {
    transactions: VecDeque<TransactionId>,
}

impl TransactionIdStream {
    pub(crate) async fn try_new(store: &TransactionStore, binding: &Binding, network_id: &NetworkId) -> Result<Self> {
        let transactions = store.enumerate(binding, network_id).await?;
        Ok(Self { transactions })
    }
}

impl Stream for TransactionIdStream {
    type Item = Result<Arc<TransactionId>>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.transactions.is_empty() {
            Poll::Ready(None)
        } else {
            Poll::Ready(Some(Ok(self.transactions.pop_front().map(Arc::new).unwrap())))
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.transactions.len(), Some(self.transactions.len()))
    }
}

#[derive(Clone)]
pub struct TransactionRecordStream {
    transactions: VecDeque<TransactionId>,
    folder: PathBuf,
}

impl TransactionRecordStream {
    pub(crate) async fn try_new(store: &TransactionStore, binding: &Binding, network_id: &NetworkId) -> Result<Self> {
        let folder = store.make_folder(binding, network_id);
        let transactions = store.enumerate(binding, network_id).await?;
        Ok(Self { transactions, folder })
    }
}

impl Stream for TransactionRecordStream {
    type Item = Result<Arc<TransactionRecord>>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.transactions.is_empty() {
            Poll::Ready(None)
        } else {
            let id = self.transactions.pop_front().unwrap();
            let path = self.folder.join(id.to_hex());
            match read_sync(&path, None) {
                Ok(transaction_data) => Poll::Ready(Some(Ok(Arc::new(transaction_data)))),
                Err(err) => Poll::Ready(Some(Err(err))),
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.transactions.len(), Some(self.transactions.len()))
    }
}

async fn read(path: &Path, secret: Option<&Secret>) -> Result<TransactionRecord> {
    let bytes = fs::read(path).await?;
    let encryptable = Encryptable::<TransactionRecord>::try_from_slice(bytes.as_slice())?;
    Ok(encryptable.decrypt(secret)?.unwrap())
}

fn read_sync(path: &Path, secret: Option<&Secret>) -> Result<TransactionRecord> {
    let bytes = fs::read_sync(path)?;
    let encryptable = Encryptable::<TransactionRecord>::try_from_slice(bytes.as_slice())?;
    Ok(encryptable.decrypt(secret)?.unwrap())
}

async fn write(path: &Path, record: &TransactionRecord, secret: Option<&Secret>, encryption_kind: EncryptionKind) -> Result<()> {
    let data = if let Some(secret) = secret {
        Encryptable::from(record.clone()).into_encrypted(secret, encryption_kind)?
    } else {
        Encryptable::from(record.clone())
    };
    fs::write(path, &borsh::to_vec(&data)?).await?;
    Ok(())
}

// Publish a complete record with a no-replace link. Staging outside the network
// directory keeps unfinished data out of the transaction enumerator.
#[cfg(not(target_arch = "wasm32"))]
fn insert_new(path: &Path, bytes: &[u8]) -> Result<bool> {
    use std::{fs, io::Write};
    let parent = path.parent().and_then(Path::parent).ok_or_else(|| Error::Custom("Missing transaction directory".into()))?;
    let temp = parent.join(format!(".discovery-{}-{}", std::process::id(), rand::random::<u64>()));
    let mut file = fs::File::create_new(&temp)?;
    let result = (|| -> Result<bool> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        match fs::hard_link(&temp, path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e.into()),
        }
    })();
    if let Err(err) = fs::remove_file(&temp) {
        log_error!("Unable to remove staged discovery: {err}");
    }
    result
}

// Node/NW uses the filesystem. Browser wallets use IndexedDB.
#[cfg(target_arch = "wasm32")]
fn insert_new(path: &Path, bytes: &[u8]) -> Result<bool> {
    use workflow_store::fs::ToPlatform;
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"flag".into(), &"wx".into())?;
    let data = js_sys::Uint8Array::from(bytes);
    match workflow_node::fs::write_file_sync(&path.to_platform_string(), data.into(), options) {
        Ok(()) => Ok(true),
        Err(e) if js_sys::Reflect::get(&e, &"code".into()).ok().and_then(|v| v.as_string()).as_deref() == Some("EEXIST") => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod discovery_tests {
    use super::*;
    use crate::{storage::TransactionData, utxo::UtxoContextId};
    use std::fs;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("wallet-discovery-{}", rand::random::<u64>()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[tokio::test]
    async fn discovery_preserves_notes_and_unreadable_records() {
        let root = Scratch::new();
        let store = TransactionStore::new(&root.0, "probe");
        let record = TransactionRecord {
            id: TransactionId::from_bytes([1; 64]),
            unixtime_msec: Some(123456),
            value: 0,
            binding: Binding::Custom(UtxoContextId::default()),
            block_daa_score: 30664,
            network_id: NetworkId::with_suffix(NetworkType::Testnet, 12),
            transaction_data: TransactionData::External { utxo_entries: vec![], aggregate_input_value: 0 },
            note: None,
            metadata: None,
        };
        let (binding, network, id) = (record.binding(), record.network_id(), record.id());
        assert!(matches!(store.load_single(binding, network, id).await, Err(Error::NoRecordsFound)));
        assert!(store.store_discovered(&record).await.unwrap());
        let mut edited = record.clone();
        edited.note = Some("keep".into());
        store.store(&[&edited]).await.unwrap();
        let path = store.make_folder(binding, network).join(id.to_hex());
        let before = fs::read(&path).unwrap();
        assert!(!store.store_discovered(&record).await.unwrap());
        assert_eq!(fs::read(&path).unwrap(), before);
        let reopened = TransactionStore::new(&root.0, "probe");
        assert_eq!(reopened.load_single(binding, network, id).await.unwrap().note.as_deref(), Some("keep"));
        fs::write(&path, [255]).unwrap();
        assert!(matches!(reopened.load_single(binding, network, id).await, Err(e) if !matches!(e, Error::NoRecordsFound)));
        assert!(!reopened.store_discovered(&record).await.unwrap());
        assert_eq!(fs::read(&path).unwrap(), [255]);
    }

    #[test]
    fn concurrent_discovery_publishes_one_complete_record() {
        let root = Scratch::new();
        let folder = root.0.join("network");
        fs::create_dir(&folder).unwrap();
        let path = &folder.join("entry");
        let barrier = &std::sync::Barrier::new(8);
        let winners = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8u8)
                .map(|i| {
                    scope.spawn(move || {
                        barrier.wait();
                        insert_new(path, &[i; 4096]).unwrap().then_some(i)
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().unwrap()).collect::<Vec<_>>()
        });
        assert_eq!(winners.len(), 1);
        assert_eq!(fs::read(path).unwrap(), vec![winners[0]; 4096]);
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
    }
}
