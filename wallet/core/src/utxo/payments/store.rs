//! Per-network signed outbox. CAS is also required across SDK instances.
//! A failed write prevents dispatch. A damaged record never means "empty".
use super::{Error, NetworkId, Result, State};
use sha2::{Digest, Sha256};

mod checkpoint;
pub(in crate::utxo) use checkpoint::{market_checkpoint, pq_checkpoint};

const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(super) fn encode(state: &State) -> Result<Vec<u8>> {
    let mut bytes = borsh::to_vec(state)?;
    state.append_locations(&mut bytes)?;
    if bytes.len() > MAX_BYTES - 32 {
        return Err(Error::custom("signed payment recovery store full"));
    }
    bytes.extend_from_slice(&Sha256::digest(&bytes));
    Ok(bytes)
}

pub(super) fn decode(bytes: &[u8], network: NetworkId) -> Result<State> {
    let bad = || Error::custom("invalid signed payment recovery store");
    if !(32..=MAX_BYTES).contains(&bytes.len()) {
        return Err(bad());
    }
    let (data, digest) = bytes.split_at(bytes.len() - 32);
    if &Sha256::digest(data)[..] != digest {
        return Err(bad());
    }
    let mut tail = data;
    let mut state = <State as borsh::BorshDeserialize>::deserialize_reader(&mut tail)?;
    state.load_locations(tail)?;
    if state.network != network.to_string() || !(matches!(state.version, 1 | 2) || cfg!(unix) && state.version == 3) || state.revision == 0 {
        return Err(bad());
    }
    state.validate()?;
    Ok(state)
}

pub(super) async fn load(network: NetworkId) -> Result<State> {
    #[cfg(target_arch = "wasm32")]
    if !workflow_core::runtime::is_node() {
        return browser(network, None).await;
    }
    let dir = directory(network)?;
    let rev = disk::revision(&dir)?;
    if rev == 0 {
        return Ok(State::empty(network));
    }
    let path = dir.join(format!("{rev}.payment"));
    let bytes = disk::read(&path)?;
    let state = decode(&bytes, network)?;
    if rev != state.revision {
        return Err(Error::StaleUtxoObservation);
    }
    #[cfg(any(unix, target_arch = "wasm32"))]
    disk::check_seal(&dir, &path, rev, &bytes)?;
    // Another writer may have advanced the journal while the former
    // primary and seal were still retained as the previous generation.
    if disk::revision(&dir)? != rev {
        return Err(Error::StaleUtxoObservation);
    }
    Ok(state)
}

pub(super) async fn save(network: NetworkId, state: &mut State) -> Result<()> {
    save_inner(network, state, || Ok(())).await
}

#[cfg(unix)]
pub(super) async fn save_reserved(
    network: NetworkId, state: &mut State, mut hold: misaka_input_reservations::Preparation,
) -> Result<()> {
    let mut publishing = false;
    let result = save_inner(network, state, || {
        publishing = true;
        Ok(hold.protect_wallet_save()?)
    }).await;
    if !publishing {
        hold.cancel_unpublished_wallet()?;
        result?;
        return Err(Error::StaleUtxoObservation);
    }
    result?;
    hold.commit()?;
    Ok(())
}

async fn save_inner(network: NetworkId, state: &mut State, before_link: impl FnOnce() -> Result<()>) -> Result<()> {
    state.validate()?;
    state.revision = state.revision.checked_add(1).ok_or(Error::StaleUtxoObservation)?;
    let bytes = encode(state)?;
    #[cfg(target_arch = "wasm32")]
    if !workflow_core::runtime::is_node() {
        return browser(network, Some((state.revision, bytes))).await.map(|_| ());
    }
    let dir = directory(network)?;
    let rev = state.revision;
    if disk::revision(&dir)? != rev - 1 {
        return Err(Error::StaleUtxoObservation);
    }
    // Only one writer can link the next generation. A late writer must
    // recheck the head even if that generation has already been collected.
    let tmp = dir.join(format!("{}.tmp", rand::random::<u128>()));
    let result = disk::publish(&dir, &tmp, &dir.join(format!("{rev}.payment")), &bytes, before_link);
    disk::remove(&tmp);
    result?;
    if disk::revision(&dir)? != rev {
        return Err(Error::StaleUtxoObservation);
    }
    if rev > 2 {
        disk::remove(&dir.join(format!("{}.payment", rev - 2)));
        disk::remove(&dir.join(format!("{}.seal", rev - 2)));
    }
    Ok(())
}

pub(super) fn directory(network: NetworkId) -> Result<std::path::PathBuf> {
    let root = workflow_store::fs::resolve_path(crate::storage::local::default_storage_folder())
        .map_err(|_| Error::custom("invalid payment recovery path"))?;
    Ok(root.join(format!("payment-v1-{network}")))
}

fn number(name: &str) -> Result<u64> {
    // The second hard link preserves the high-water mark even if a
    // primary file is lost. Never fall back to a previous Signed revision.
    let Some(number) = name.strip_suffix(".payment").or_else(|| name.strip_suffix(".seal")) else {
        return Ok(0);
    };
    let rev = number.parse::<u64>().map_err(|_| Error::StaleUtxoObservation)?;
    if rev == 0 || number != rev.to_string() {
        return Err(Error::StaleUtxoObservation);
    }
    Ok(rev)
}

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use super::*;
    use std::{
        fs,
        io::{Read, Write},
        path::Path,
    };

    pub(super) fn revision(dir: &Path) -> Result<u64> {
        let entries = match fs::read_dir(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            result => result?,
        };
        let mut rev = 0;
        for file in entries {
            rev = rev.max(number(&file?.file_name().to_string_lossy())?);
        }
        Ok(rev)
    }

    pub(super) fn read(file: &Path) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        fs::File::open(file)?.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// The primary is the revision CAS. Reinstall only its second link
    /// after rechecking the current, decoded original. A seal alone never
    /// restores a lost primary or a right to dispatch an older revision.
    #[cfg(unix)]
    pub(super) fn check_seal(dir: &Path, path: &Path, rev: u64, original: &[u8]) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let seal = path.with_extension("seal");
        let primary = path.symlink_metadata()?;
        if !primary.is_file() || primary.mode() & 0o077 != 0 {
            return Err(Error::StaleUtxoObservation);
        }
        let same_file = |other: &fs::Metadata| {
            other.is_file() && (other.dev(), other.ino()) == (primary.dev(), primary.ino())
        };
        match seal.symlink_metadata() {
            Ok(meta) if same_file(&meta) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(Error::StaleUtxoObservation),
        }
        let guard = fs::File::open(dir)?;
        misaka_input_reservations::shared::lock_payment_writer(&guard).map_err(|_| Error::StaleUtxoObservation)?;
        if revision(dir)? != rev || !same_file(&path.symlink_metadata()?) || read(path)? != original {
            return Err(Error::StaleUtxoObservation);
        }
        fs::hard_link(path, &seal)?;
        guard.sync_all()?;
        Ok(())
    }

    pub(super) fn publish(
        dir: &Path, tmp: &Path, file: &Path, bytes: &[u8], before_link: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut folder = fs::DirBuilder::new();
        let mut options = fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            folder.mode(0o700);
            options.mode(0o600);
        }
        folder.recursive(true).create(dir)?;
        let mut out = options.create_new(true).write(true).open(tmp)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        // Recheck CAS after serializing local publishers. A losing writer
        // must not leave a protected reservation for an unpublished row.
        #[cfg(unix)]
        let _writer = {
            let lock = fs::File::open(dir)?;
            misaka_input_reservations::shared::lock_payment_writer(&lock).map_err(|_| Error::StaleUtxoObservation)?;
            let next = number(file.file_name().and_then(|s| s.to_str()).ok_or(Error::StaleUtxoObservation)?)?;
            if revision(dir)?.checked_add(1) != Some(next) {
                return Err(Error::StaleUtxoObservation);
            }
            lock
        };
        before_link()?;
        fs::hard_link(tmp, file)?;
        fs::hard_link(tmp, file.with_extension("seal"))?;
        #[cfg(unix)]
        {
            fs::File::open(dir)?.sync_all()?;
            if let Some(root) = dir.parent() {
                fs::File::open(root)?.sync_all()?;
            }
        }
        Ok(())
    }

    pub(super) fn remove(path: &Path) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(target_arch = "wasm32")]
mod disk {
    use super::*;
    use js_sys::{Object, Reflect, Uint8Array};
    use std::path::Path;
    use wasm_bindgen::prelude::*;
    use workflow_node::fs;

    #[wasm_bindgen]
    extern "C" {
        type FileSystem;
        #[wasm_bindgen(method, catch, js_name = lstatSync)]
        fn metadata(this: &FileSystem, file: &str, opts: &Object) -> std::result::Result<JsValue, JsValue>;
        #[wasm_bindgen(method, catch, js_name = linkSync)]
        fn link(this: &FileSystem, from: &str, to: &str) -> std::result::Result<(), JsValue>;
        #[wasm_bindgen(method, catch, js_name = openSync)]
        fn open(this: &FileSystem, path: &str, flags: &str) -> std::result::Result<i32, JsValue>;
        #[wasm_bindgen(method, catch, js_name = fsyncSync)]
        fn sync(this: &FileSystem, fd: i32) -> std::result::Result<(), JsValue>;
        #[wasm_bindgen(method, catch, js_name = closeSync)]
        fn close(this: &FileSystem, fd: i32) -> std::result::Result<(), JsValue>;
    }

    fn failure(_: JsValue) -> Error {
        Error::custom("signed payment recovery filesystem unavailable")
    }
    fn path(file: &Path) -> Result<&str> {
        file.to_str().ok_or(Error::StaleUtxoObservation)
    }

    pub(super) fn revision(dir: &Path) -> Result<u64> {
        let dir = path(dir)?;
        if !fs::exists_sync(dir).map_err(failure)? {
            return Ok(0);
        }
        let entries = workflow_node::require("fs");
        let read = Reflect::get(&entries, &"readdirSync".into()).map_err(failure)?.dyn_into::<js_sys::Function>().map_err(failure)?;
        let mut rev = 0;
        for file in js_sys::Array::from(&read.call1(&entries, &dir.into()).map_err(failure)?).iter() {
            rev = rev.max(number(&file.as_string().ok_or(Error::StaleUtxoObservation)?)?);
        }
        Ok(rev)
    }

    pub(super) fn read(file: &Path) -> Result<Vec<u8>> {
        let file = path(file)?;
        let size = Reflect::get(&fs::stat_sync(file).map_err(failure)?, &"size".into()).map_err(failure)?;
        if size.as_f64().is_none_or(|n| n > MAX_BYTES as f64) {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(Uint8Array::new(&fs::read_file_sync(file, Object::new()).map_err(failure)?).to_vec())
    }

    // Node's default numeric inode can lose precision. Inspect both
    // directory entries without following links, using BigInt identities.
    fn identity(module: &FileSystem, file: &Path) -> Result<Option<(JsValue, JsValue)>> {
        let opts = Object::new();
        Reflect::set(&opts, &"bigint".into(), &JsValue::TRUE).map_err(failure)?;
        Reflect::set(&opts, &"throwIfNoEntry".into(), &JsValue::FALSE).map_err(failure)?;
        let meta = module.metadata(path(file)?, &opts).map_err(failure)?;
        if meta.is_undefined() {
            return Ok(None);
        }
        let regular = Reflect::get(&meta, &"isFile".into()).map_err(failure)?
            .dyn_into::<js_sys::Function>().map_err(failure)?.call0(&meta).map_err(failure)?;
        let dev = Reflect::get(&meta, &"dev".into()).map_err(failure)?;
        let ino = Reflect::get(&meta, &"ino".into()).map_err(failure)?;
        if regular.as_bool() != Some(true) || !dev.is_bigint() || !ino.is_bigint() {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(Some((dev, ino)))
    }

    pub(super) fn check_seal(dir: &Path, file: &Path, rev: u64, original: &[u8]) -> Result<()> {
        let module: FileSystem = workflow_node::require("fs").unchecked_into();
        let primary = identity(&module, file)?.ok_or(Error::StaleUtxoObservation)?;
        let seal = file.with_extension("seal");
        // Legacy revisions and interruptions before link #2 retain their
        // checked primary. A seal by itself never creates a primary.
        if identity(&module, &seal)?.is_none() {
            if revision(dir)? != rev || read(file)? != original {
                return Err(Error::StaleUtxoObservation);
            }
            module.link(path(file)?, path(&seal)?).map_err(failure)?;
            sync(&module, path(dir)?)?;
        }
        if identity(&module, &seal)?.as_ref() != Some(&primary)
            || identity(&module, file)?.as_ref() != Some(&primary)
            || revision(dir)? != rev
        {
            return Err(Error::StaleUtxoObservation);
        }
        Ok(())
    }

    fn sync(module: &FileSystem, name: &str) -> Result<()> {
        let fd = module.open(name, "r").map_err(failure)?;
        let synced = module.sync(fd).map_err(failure);
        module.close(fd).map_err(failure)?;
        synced
    }

    pub(super) fn publish(
        dir: &Path, tmp: &Path, file: &Path, bytes: &[u8], before_link: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let module: FileSystem = workflow_node::require("fs").unchecked_into();
        let opts = Object::new();
        Reflect::set(&opts, &"mode".into(), &0o700.into()).map_err(failure)?;
        Reflect::set(&opts, &"recursive".into(), &true.into()).map_err(failure)?;
        fs::mkdir_sync(path(dir)?, opts).map_err(failure)?;
        let opts = Object::new();
        Reflect::set(&opts, &"mode".into(), &0o600.into()).map_err(failure)?;
        Reflect::set(&opts, &"flag".into(), &"wx".into()).map_err(failure)?;
        fs::write_file_sync(path(tmp)?, Uint8Array::from(bytes).into(), opts).map_err(failure)?;
        sync(&module, path(tmp)?)?;
        before_link()?;
        module.link(path(tmp)?, path(file)?).map_err(failure)?;
        module.link(path(tmp)?, path(&file.with_extension("seal"))?).map_err(failure)?;
        sync(&module, path(dir)?)?;
        if let Some(root) = dir.parent() {
            sync(&module, path(root)?)?;
        }
        Ok(())
    }

    pub(super) fn remove(file: &Path) {
        if let Some(name) = file.to_str() {
            let _ = fs::unlink_sync(name);
        }
    }
}

// Keep the existing Borsh row and store name. A separate key in the
// same IndexedDB transaction distinguishes a lost primary from first use.
// Its digest covers the network, full revision and signed bytes. This
// cannot detect loss or rollback of the entire origin.
#[cfg(any(test, target_arch = "wasm32"))]
fn browser_state(network: NetworkId, primary: Option<&[u8]>, seal: Option<&[u8]>) -> Result<State> {
    match (primary, seal) {
        (None, None) => Ok(State::empty(network)),
        (None, Some(_)) => Err(Error::StaleUtxoObservation),
        (Some(bytes), expected) => {
            if expected.is_some_and(|digest| digest != &Sha256::digest(bytes)[..]) {
                return Err(Error::StaleUtxoObservation);
            }
            decode(bytes, network)
        }
    }
}

#[cfg(target_arch = "wasm32")]
async fn browser(network: NetworkId, write: Option<(u64, Vec<u8>)>) -> Result<State> {
    use indexed_db_futures::prelude::*;
    use js_sys::Uint8Array;
    use wasm_bindgen::prelude::*;
    use workflow_core::task::call_async_no_send;
    call_async_no_send!(async move {
        let failed = |_| Error::custom("signed payment recovery database unavailable");
        let mut req = IdbDatabase::open_u32("wallet-payments-v1", 1).map_err(failed)?;
        req.set_on_upgrade_needed(Some(|event: &IdbVersionChangeEvent| -> std::result::Result<(), JsValue> {
            event.db().create_object_store("payments")?;
            Ok(())
        }));
        let db = req.await.map_err(failed)?;
        let mode = if write.is_some() { IdbTransactionMode::Readwrite } else { IdbTransactionMode::Readonly };
        let tx = db.transaction_on_one_with_mode("payments", mode).map_err(failed)?;
        let store = tx.object_store("payments").map_err(failed)?;
        let key = network.to_string();
        let seal_key = format!("seal-v1/{key}");
        let primary = store.get_owned(&key).map_err(failed)?;
        let seal = store.get_owned(&seal_key).map_err(failed)?;
        let bounded = |value: Option<JsValue>, limit: usize| -> Result<Option<Vec<u8>>> {
            value.map(|raw| {
                let array = raw.dyn_into::<Uint8Array>().map_err(|_| Error::StaleUtxoObservation)?;
                if array.length() as usize > limit {
                    return Err(Error::StaleUtxoObservation);
                }
                Ok(array.to_vec())
            }).transpose()
        };
        let primary = bounded(primary.await.map_err(failed)?, MAX_BYTES)?;
        let seal = bounded(seal.await.map_err(failed)?, 32)?;
        let current = browser_state(network, primary.as_deref(), seal.as_deref())?;
        if let Some((rev, bytes)) = write {
            if current.revision.checked_add(1) != Some(rev) {
                return Err(Error::StaleUtxoObservation);
            }
            let digest = Sha256::digest(&bytes);
            // Enqueue the witness first. Even a synchronous failure queuing
            // the primary must not leave the old row eligible for dispatch.
            store.put_key_val_owned(seal_key.as_str(), &Uint8Array::from(&digest[..])).map_err(failed)?;
            store.put_key_val_owned(key.as_str(), &Uint8Array::from(bytes.as_slice())).map_err(failed)?;
        }
        drop(store);
        tx.await.into_result().map_err(failed)?;
        db.close();
        Ok(current)
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    #[test]
    fn browser_payment_seal_binds_the_entire_revision_and_never_recreates_a_lost_primary() -> Result<()> {
        use kaspa_consensus_core::network::NetworkType;
        let net = NetworkId::new(NetworkType::Mainnet);
        assert_eq!(browser_state(net, None, None)?.revision, 0);
        let mut state = State::empty(net);
        state.revision = (1u64 << 53) + 1;
        let legacy = encode(&state)?;
        assert_eq!(browser_state(net, Some(&legacy), None)?.revision, state.revision);
        state.revision += 1;
        let bytes = encode(&state)?;
        let digest = Sha256::digest(&bytes);
        let seal = Some(&digest[..]);
        assert_eq!(browser_state(net, Some(&bytes), seal)?.revision, state.revision);
        assert!(browser_state(net, None, seal).is_err());
        assert!(browser_state(net, Some(&legacy), seal).is_err());
        assert!(browser_state(net, Some(&bytes), Some(&digest[..31])).is_err());
        assert!(browser_state(NetworkId::new(NetworkType::Simnet), Some(&bytes), seal).is_err());
        Ok(())
    }

    #[test]
    fn one_revision_one_writer_and_missing_primary_never_rewinds() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("wallet-payment-cas-{}", rand::random::<u128>()));
        std::fs::create_dir(&dir)?;
        let first = dir.join("1.payment");
        let next = dir.join("2.payment");
        let a = dir.join("a.tmp");
        let b = dir.join("b.tmp");
        let c = dir.join("c.tmp");
        disk::publish(&dir, &a, &first, b"signed", || Ok(()))?;
        disk::publish(&dir, &b, &next, b"uncertain", || Ok(()))?;
        assert!(disk::publish(&dir, &c, &next, b"competing", || Ok(())).is_err());
        assert_eq!(disk::read(&next)?, b"uncertain");
        #[cfg(unix)]
        {
            let seal = next.with_extension("seal");
            std::fs::remove_file(&seal)?;
            assert!(disk::check_seal(&dir, &next, 2, b"signed").is_err());
            disk::check_seal(&dir, &next, 2, b"uncertain")?;
            // A restored seal must pass the existing-link check on the next read.
            disk::check_seal(&dir, &next, 2, b"uncertain")?;
            std::fs::remove_file(&seal)?;
            std::fs::hard_link(&first, &seal)?;
            assert!(disk::check_seal(&dir, &next, 2, b"uncertain").is_err());
            std::fs::remove_file(&seal)?;
            std::fs::hard_link(&next, &seal)?;
        }
        std::fs::remove_file(&next)?;
        assert_eq!(disk::revision(&dir)?, 2);
        assert!(disk::read(&next).is_err());
        for file in [first, a, b, c, dir.join("1.seal"), dir.join("2.seal")] {
            std::fs::remove_file(file)?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
