//! Read-only check of the native wallet's Borsh payment-v1 journal at join.
//! The wallet drives migration and compares these fields to its actual
//! encoder in a cross-crate regression. No key or transaction leaves the home.
use super::*;
use borsh::BorshDeserialize;
use kaspa_consensus_core::{Hash64, network::NetworkId, tx::Transaction};
use sha2::{Digest, Sha256};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ROWS: usize = 2048;

// Fixed Borsh tags in wallet/core/src/utxo/payments.rs. Do not turn legacy
// rows into genesis-bound rows here. That requires a selected-history read.
fn genesis(reader: &mut &[u8], tx: &Transaction) -> io::Result<Hash64> {
    match u8::deserialize_reader(reader)? {
        4 => {
            let (_, genesis, _) = <(u64, Hash64, [u8; 32])>::deserialize_reader(reader)?;
            Ok(genesis)
        }
        5 => {
            let (_, genesis, _, _) = <(u64, Option<Hash64>, [u8; 32], [u8; 32])>::deserialize_reader(reader)?;
            genesis.ok_or_else(sync_required)
        }
        6..=8 => Hash64::deserialize_reader(reader),
        9 => {
            let (_, genesis) = <(u64, Hash64)>::deserialize_reader(reader)?;
            Ok(genesis)
        }
        // Phase::Recorded. Verify the exact original before importing
        // its input set. Enrollment never creates a dispatch capability.
        10 => {
            let (genesis, parent, _commitment, _epoch, daa) = <(Hash64, Hash64, Hash64, u64, u64)>::deserialize_reader(reader)?;
            let sample = Option::<(u64, u64)>::deserialize_reader(reader)?;
            let _endpoint = Option::<[u8; 32]>::deserialize_reader(reader)?;
            let (packet, attempt, remaining, _ack) = <([u8; 32], u8, u8, bool)>::deserialize_reader(reader)?;
            if parent == Hash64::default() || sample.is_some_and(|(selected, _)| selected > daa)
                || attempt != 1 || remaining != 0 || tx.inputs.iter().any(|i| i.signature_script.is_empty())
                || Sha256::digest(borsh::to_vec(tx)?)[..] != packet
            {
                return Err(invalid());
            }
            Ok(genesis)
        }
        0..=3 => Err(sync_required()),
        _ => Err(invalid()),
    }
}

fn sync_required() -> io::Error {
    io::Error::other("synchronize the original wallet and its payment reservations before joining")
}

// PAYLOC01 is covered by the same checksum and hard-link seal as the
// payment rows. Never import locations independently or infer a grant.
struct Scope {
    packet: [u8; 32],
    selected: Option<(Hash64, u64)>,
    revoked: Option<Hash64>,
}

fn locations(mut tail: &[u8], scopes: &[Scope]) -> io::Result<()> {
    if tail.is_empty() {
        return Ok(());
    }
    tail = tail.strip_prefix(b"PAYLOC01").ok_or_else(invalid)?;
    if u32::deserialize_reader(&mut tail)? as usize != scopes.len() {
        return Err(invalid());
    }
    type Place = (Hash64, Hash64, Hash64, u32, u32, u64, [u8; 32]);
    let mut any = false;
    for scope in scopes {
        for expected in [scope.selected, scope.revoked.map(|block| (block, u64::MAX))] {
            let Some((block, parent, source, index, offset, daa, digest)) = Option::<Place>::deserialize_reader(&mut tail)?
                else { continue };
            if expected.is_none_or(|(id, observed)| block != id || daa > observed)
                || [block, parent, source].contains(&Hash64::default()) || block == parent || block == source
                || index == 0 || offset == 0 || digest != scope.packet
            {
                return Err(invalid());
            }
            any = true;
        }
    }
    if !any || !tail.is_empty() { return Err(invalid()); }
    Ok(())
}

fn decode(bytes: &[u8], dir: &Path, network: &str, revision: u64) -> io::Result<Vec<WalletHold>> {
    if !(32..=MAX_BYTES).contains(&bytes.len()) {
        return Err(invalid());
    }
    let (mut wire, checksum) = bytes.split_at(bytes.len() - 32);
    if &Sha256::digest(wire)[..] != checksum {
        return Err(invalid());
    }
    let (version, net, rev, cursor, count) =
        <(u8, String, u64, Option<Hash64>, u32)>::deserialize_reader(&mut wire)?;
    if !(1..=3).contains(&version) || net != network || rev != revision || rev == 0
        || count as usize > MAX_ROWS || cursor == Some(Hash64::default()) || cursor.is_none() != (count == 0)
    {
        return Err(invalid());
    }
    if version != 3 && count != 0 {
        return Err(sync_required());
    }
    let mut genesis_id = None;
    let mut ids = BTreeSet::new();
    let mut points = BTreeSet::new();
    let mut holds = Vec::new();
    let mut scopes = Vec::new();
    for _ in 0..count {
        let before = wire;
        let tx = Transaction::deserialize_reader(&mut wire)?;
        let packet = Sha256::digest(&before[..before.len() - wire.len()]).into();
        let anchor = Hash64::deserialize_reader(&mut wire)?;
        let signing = matches!(wire.first().copied(), Some(4 | 9));
        let chain = genesis(&mut wire, &tx)?;
        let (selected, revoked) = <(Option<(Hash64, u64)>, Option<Hash64>)>::deserialize_reader(&mut wire)?;
        if signing && (selected.is_some() || revoked.is_some()) {
            return Err(invalid());
        }
        scopes.push(Scope { packet, selected, revoked });
        if genesis_id.replace(chain).is_some_and(|prior| prior != chain)
            || tx.inputs.is_empty() || !tx.id_is_current() || !ids.insert(tx.id())
            || tx.inputs.iter().any(|i| !points.insert((i.previous_outpoint.transaction_id, i.previous_outpoint.index)))
        {
            return Err(invalid());
        }
        holds.push(WalletHold::new(dir, chain, anchor, tx.id(), tx.inputs.iter().map(|i| i.previous_outpoint))?);
    }
    locations(wire, &scopes)?;
    Ok(holds)
}

fn head(dir: &Path) -> io::Result<u64> {
    let mut max = 0;
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let label = name.to_str().ok_or_else(invalid)?;
        if let Some(s) = label.strip_suffix(".payment").or_else(|| label.strip_suffix(".seal")) {
            let n = s.parse::<u64>().map_err(|_| invalid())?;
            if n == 0 || n.to_string() != s {
                return Err(invalid());
            }
            max = max.max(n);
        }
    }
    Ok(max)
}

fn check(root: &Path, dir: &Path, network: &str, shared_book: Option<(&Path, Hash64)>) -> io::Result<()> {
    let folder = existing(dir)?;
    shared::lock(&folder, libc::LOCK_SH)?;
    let rev = head(dir)?;
    if rev == 0 {
        return Ok(());
    }
    let path = dir.join(format!("{rev}.payment"));
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 || meta.len() > MAX_BYTES as u64 {
        return Err(invalid());
    }
    // Never cross a missing primary or mismatched seal. A missing seal is
    // possible between the two links. Reopen the original wallet first.
    let seal = path.with_extension("seal").symlink_metadata()?;
    if !seal.is_file() || (seal.dev(), seal.ino()) != (meta.dev(), meta.ino()) {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    for hold in decode(&bytes, dir, network, rev)? {
        hold.verify_enrollment(root, shared_book)?;
    }
    if head(dir)? != rev {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn verify(root: &Path, extra: &[PathBuf], shared_book: Option<(&Path, Hash64)>) -> io::Result<()> {
    let default = root.parent().ok_or_else(invalid)?.join(".kaspa");
    for path in std::iter::once(&default).chain(extra) {
        let files = match fs::read_dir(path) {
            Err(e) if path == &default && e.kind() == ErrorKind::NotFound && !extra.contains(path) => continue,
            result => result?,
        };
        for file in files {
            let file = file?;
            let name = file.file_name();
            let Some(network) = name.to_str().and_then(|s| s.strip_prefix("payment-v1-")) else { continue };
            let id: NetworkId = network.parse().map_err(|_| invalid())?;
            if id.to_string() != network {
                return Err(invalid());
            }
            check(root, &file.path(), network, shared_book)?;
        }
    }
    Ok(())
}
