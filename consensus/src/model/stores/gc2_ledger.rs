//! Fixed, separately versioned GC2 records. The legacy VirtualState bytes stay
//! unchanged. Decoded rows are data; the execution owner rebinds them to actual
//! accepted folds before exposing an authority-bearing capability.
use super::virtual_state::VirtualState;
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    BlockHash, Hash64,
    muhash::MuHashExtensions,
    palw_gc2::{
        header::{Gc2AcceptedLink, Gc2LinkRecord},
        profile::Gc2Profile,
    },
};
use kaspa_database::{
    prelude::{DB, StoreError, StoreResult},
    registry::DatabaseStorePrefixes,
};
use kaspa_muhash::MuHash;
use rocksdb::WriteBatch;
use sha3::{Digest, Sha3_512};
use std::sync::Arc;

mod compact;
pub(crate) use compact::{Sweep as LinkSweep, check_link_extent};
/// A complete inventory must also expand compact records on unselected
/// branches. This checks the stored digest only. No authority-bearing link
/// can be obtained without the ordinary accepted-fold checks.
pub(crate) fn verify_restored_link(value: &[u8], expected: Gc2LinkRecord) -> StoreResult<()> {
    compact::decode(value, expected).map(|_| ())
}

mod publication_v2;
pub(crate) use publication_v2::{Gc2VirtualPublication, Gc2VirtualSidecarV2, GC2_VIRTUAL_MAX_BYTES};

const VIRTUAL_MAGIC: &[u8; 8] = b"MSKGCV01";
const LINK_MAGIC: &[u8; 8] = b"MSKGCL02";
pub(crate) const GC2_VIRTUAL_BYTES: usize = 8 + 2 + 11 * 64 + 8;
const PARENT_LEAF_CAP: usize = 350;
const _: () = assert!(PARENT_LEAF_CAP == kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PALW_FORK_CHOICE_LEAF_V3_LEN);
pub(crate) const GC2_LINK_BYTES: usize = 8 + 2 + (2 + 6 * 64) + 64 + 8 + 8 + 2 + PARENT_LEAF_CAP;

fn invalid(message: impl Into<String>) -> StoreError {
    StoreError::DataInconsistency(message.into())
}
fn unavailable(message: impl Into<String>) -> StoreError {
    StoreError::LocalResourceUnavailable(message.into())
}

/// Fixed width, no collection lengths and no generic bincode allocation. This
/// row identifies the base of VirtualState.utxo_diff independently of raw
/// GHOSTDAG. Its generation is a local publication identity, never consensus work.
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(crate) struct Gc2VirtualSidecarV1 {
    pub version: u16,
    pub protocol_profile: Hash64,
    pub network: Hash64,
    pub genesis: Hash64,
    pub ledger_tip: Hash64,
    pub secure_head: Hash64,
    pub parent_palw_commitment: Hash64,
    pub parent_utxo_commitment: Hash64,
    pub parent_evm_commitment: Hash64,
    pub effective_order: Hash64,
    pub virtual_binding: Hash64,
    pub certified_index: Hash64,
    pub generation: u64,
}
impl Gc2VirtualSidecarV1 {
    pub fn check_shape(&self) -> StoreResult<()> {
        if self.version != 1
            || self.generation == 0
            || [
                self.protocol_profile,
                self.network,
                self.genesis,
                self.ledger_tip,
                self.secure_head,
                self.parent_palw_commitment,
                self.parent_utxo_commitment,
                self.effective_order,
                self.virtual_binding,
                self.certified_index,
            ]
            .contains(&Hash64::default())
        {
            return Err(invalid("invalid GC2 virtual sidecar version or fixed identity"));
        }
        Ok(())
    }
    pub fn check_profile(&self, profile: Gc2Profile) -> StoreResult<()> {
        self.check_shape()?;
        if self.protocol_profile != profile.id()
            || self.network != profile.manifest().network
            || self.genesis != profile.manifest().genesis
        {
            return Err(invalid("GC2 virtual sidecar differs from installed profile"));
        }
        Ok(())
    }
    pub fn check_view(&self, profile: Gc2Profile, state: &VirtualState) -> StoreResult<()> {
        self.check_profile(profile)?;
        if !profile.active_at(state.daa_score)
            || !state.parents.contains(&self.ledger_tip)
            || virtual_binding(profile, state)? != self.virtual_binding
        {
            return Err(invalid("GC2 sidecar and captured virtual view differ"));
        }
        Ok(())
    }
    pub fn encode(&self) -> StoreResult<[u8; GC2_VIRTUAL_BYTES]> {
        self.check_shape()?;
        encode_fixed(VIRTUAL_MAGIC, self)
    }
    pub fn decode(raw: &[u8]) -> StoreResult<Self> {
        if raw.len() != GC2_VIRTUAL_BYTES || !raw.starts_with(VIRTUAL_MAGIC) {
            return Err(invalid("GC2 virtual sidecar has a noncanonical extent or tag"));
        }
        let row: Self = borsh::from_slice(&raw[8..]).map_err(|e| invalid(e.to_string()))?;
        row.check_shape()?;
        Ok(row)
    }
}

fn encode_fixed<T: BorshSerialize, const N: usize>(tag: &[u8; 8], value: &T) -> StoreResult<[u8; N]> {
    let mut bytes = [0; N];
    bytes[..8].copy_from_slice(tag);
    let mut remaining = &mut bytes[8..];
    value.serialize(&mut remaining).map_err(|e| invalid(e.to_string()))?;
    if !remaining.is_empty() {
        return Err(invalid("GC2 fixed codec extent mismatch"));
    }
    Ok(bytes)
}
fn link_key(block: BlockHash) -> [u8; 65] {
    let mut key = [0; 65];
    key[0] = DatabaseStorePrefixes::Gc2AcceptedLinksV1.into();
    key[1..].copy_from_slice(block.as_byte_slice());
    key
}
/// The local record retains the actual parent opening as well as its inner
/// post-state root. Header PALW commitments can wrap that root in a rule leaf;
/// comparing an unwrapped delta root with the header would verify the wrong
/// contract. The leaf is preserved for binding, never treated as GC2 credit.
#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(crate) struct Gc2StoredLinkV2 {
    pub version: u16,
    pub record: Gc2LinkRecord,
    pub parent_inner_root: Hash64,
    pub parent_daa: u64,
    pub parent_blue: u64,
    leaf_len: u16,
    leaf: [u8; PARENT_LEAF_CAP],
}
impl Gc2StoredLinkV2 {
    fn from_parent(
        link: &Gc2AcceptedLink,
        parent: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        params: &kaspa_consensus_core::config::params::Params,
    ) -> StoreResult<Self> {
        let point = parent.last_point().ok_or_else(|| invalid("GC2 link parent has no accepted point"))?;
        if point.block != link.parent() {
            return Err(invalid("GC2 accepted link parent differs from native state"));
        }
        let _owner = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(
            (PARENT_LEAF_CAP + GC2_LINK_BYTES) as u64,
        )
        .map_err(|e| unavailable(e.to_string()))?;
        let opening = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(parent, params)
            .ok_or_else(|| invalid("GC2 accepted link cannot construct its actual parent opening"))?;
        if opening.leaf.len() > PARENT_LEAF_CAP || opening.committed_root() != link.parent_palw_commitment() {
            return Err(invalid("GC2 accepted link differs from actual committed parent opening"));
        }
        let mut leaf = [0; PARENT_LEAF_CAP];
        leaf[..opening.leaf.len()].copy_from_slice(&opening.leaf);
        Ok(Self {
            version: 2,
            record: link.record(),
            parent_inner_root: opening.inner_root,
            parent_daa: point.daa_score,
            parent_blue: point.blue_score,
            leaf_len: opening.leaf.len() as u16,
            leaf,
        })
    }
    pub fn verify_parent(
        &self,
        params: &kaspa_consensus_core::config::params::Params,
        parent: &kaspa_consensus_core::header::Header,
        actual_inner_root: Hash64,
    ) -> StoreResult<Hash64> {
        if parent.hash != self.record.parent
            || kaspa_consensus_core::hashing::header::hash(parent) != parent.hash
            || (parent.daa_score, parent.blue_score) != (self.parent_daa, self.parent_blue)
            || actual_inner_root != self.parent_inner_root
        {
            return Err(invalid("GC2 retained parent point or inner post-root differs from actual history"));
        }
        let point = kaspa_consensus_core::palw_fork_choice_commitment_v1::PalwForkChoicePointV1 {
            block: parent.hash,
            daa_score: parent.daa_score,
            blue_score: parent.blue_score,
        };
        kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::palw_verify_committed_leaf_v2(
            params,
            &self.record.parent_palw_commitment,
            &point,
            &self.leaf[..self.leaf_len as usize],
            &self.parent_inner_root,
        )
        .map_err(|e| invalid(format!("GC2 actual parent opening is invalid: {e:?}")))?;
        Ok(self.record.parent_palw_commitment)
    }
}
fn decode_link(raw: &[u8], block: BlockHash) -> StoreResult<Gc2StoredLinkV2> {
    if raw.len() != GC2_LINK_BYTES || !raw.starts_with(LINK_MAGIC) {
        return Err(invalid("GC2 accepted link has a noncanonical extent or tag"));
    }
    let stored: Gc2StoredLinkV2 = borsh::from_slice(&raw[8..]).map_err(|e| invalid(e.to_string()))?;
    let row = stored.record;
    if stored.version != 2
        || row.version != 1
        || row.block != block
        || stored.leaf_len as usize > PARENT_LEAF_CAP
        || stored.leaf[stored.leaf_len as usize..].iter().any(|byte| *byte != 0)
        || [
            stored.parent_inner_root,
            row.profile,
            row.block,
            row.parent,
            row.parent_palw_commitment,
            row.utxo_commitment,
            row.ordered_acceptance_root,
        ]
        .contains(&Hash64::default())
    {
        return Err(invalid("GC2 accepted link key, version, padding or fixed identity mismatch"));
    }
    Ok(stored)
}

/// Created from an actual fold-bound capability and actual native parent.
/// No Deserialize/Clone: stage this once with the same block's ordinary batch.
pub(crate) struct PreparedGc2AcceptedLinkV2 {
    stored: Gc2StoredLinkV2,
}
impl PreparedGc2AcceptedLinkV2 {
    pub fn from_actual_fold(link: &Gc2AcceptedLink, parent: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        params: &kaspa_consensus_core::config::params::Params) -> StoreResult<Self> {
        Ok(Self { stored: Gc2StoredLinkV2::from_parent(link, parent, params)? })
    }
    pub fn block(&self) -> BlockHash { self.stored.record.block }
    pub(crate) fn multiset_parent(&self) -> BlockHash { self.stored.record.parent }
}

#[derive(Clone)]
pub(crate) struct DbGc2LedgerStore {
    db: Arc<DB>,
}
impl DbGc2LedgerStore {
    pub fn new(db: Arc<DB>) -> Self {
        Self { db }
    }
    pub fn virtual_record(&self) -> StoreResult<Option<Gc2VirtualPublication>> {
        self.db.get_pinned([u8::from(DatabaseStorePrefixes::Gc2VirtualV1)])?.map(|raw| Gc2VirtualPublication::decode(&raw)).transpose()
    }
    /// Called under the same virtual writer as the old VirtualState and UTXO
    /// diff. Merely staging this row must not publish a new LKG cache.
    pub fn stage_virtual(&self, batch: &mut WriteBatch, row: &Gc2VirtualPublication) -> StoreResult<()> {
        row.check_shape()?;
        match self.virtual_record()? {
            Some(previous) => {
                if (previous.protocol_profile, previous.network, previous.genesis) != (row.protocol_profile, row.network, row.genesis)
                    || previous.generation.checked_add(1) != Some(row.generation)
                    || previous.format_version() > row.format_version()
                {
                    return Err(invalid("GC2 virtual publication changed profile, skipped generation or downgraded confirmation"));
                }
            }
            None if row.generation != 1 => return Err(invalid("initial GC2 virtual publication must have generation one")),
            None => (),
        }
        batch.put([u8::from(DatabaseStorePrefixes::Gc2VirtualV1)], row.encode()?.as_bytes());
        Ok(())
    }
    pub fn accepted_record(&self, expected: Gc2LinkRecord) -> StoreResult<Option<Gc2StoredLinkV2>> {
        self.db.get_pinned(link_key(expected.block))?.map(|raw| compact::decode(&raw, expected)).transpose()
    }
    /// Only the ordinary owner can supply this opaque, actual-fold-bound link.
    /// Stage it with status, acceptance, UTXO and PALW deltas in the SAME batch.
    pub fn stage_accepted_link(
        &self,
        batch: &mut WriteBatch,
        link: &Gc2AcceptedLink,
        parent: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        params: &kaspa_consensus_core::config::params::Params,
    ) -> StoreResult<()> {
        self.stage_prepared_link(batch, PreparedGc2AcceptedLinkV2::from_actual_fold(link, parent, params)?)
    }

    pub fn stage_prepared_link(&self, batch: &mut WriteBatch, prepared: PreparedGc2AcceptedLinkV2) -> StoreResult<()> {
        let stored = prepared.stored;
        let bytes = compact::encode(&stored)?;
        if let Some(previous) = self.accepted_record(stored.record)? {
            if previous != stored {
                return Err(invalid("immutable GC2 accepted link changed"));
            }
            return Ok(());
        }
        batch.put(link_key(stored.record.block), bytes);
        Ok(())
    }
}

/// Account for one temporary view of the diff. Reopening also needs
/// this lease before materializing the reversed parent overlay.
pub(crate) fn reserve_virtual_diff(
    state: &VirtualState,
) -> StoreResult<Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>> {
    // The diff is already owned by the ordinary UTXO transition. Admit an
    // additional request proportional to its actual typed extent BEFORE the
    // cryptographic walk; this is a local capacity gate, not a consensus cap.
    let entries = state
        .utxo_diff
        .add
        .len()
        .checked_add(state.utxo_diff.remove.len())
        .ok_or_else(|| unavailable("GC2 virtual diff entry extent overflow"))?;
    let base = entries
        .checked_mul(
            std::mem::size_of::<kaspa_consensus_core::tx::TransactionOutpoint>()
                + std::mem::size_of::<kaspa_consensus_core::tx::UtxoEntry>(),
        )
        .and_then(|n| n.checked_add(3 * std::mem::size_of::<MuHash>() + 512))
        .ok_or_else(|| unavailable("GC2 virtual diff workspace overflow"))?;
    let mut diff_owner = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(base as u64)
        .map_err(|e| unavailable(e.to_string()))?;
    let scripts = state
        .utxo_diff
        .add
        .values()
        .chain(state.utxo_diff.remove.values())
        .try_fold(0u64, |n, entry| n.checked_add(entry.script_public_key.script().len() as u64))
        .ok_or_else(|| unavailable("GC2 virtual diff script extent overflow"))?;
    if let Some(owner) = &mut diff_owner {
        owner.grow_pending_memory_v1(scripts).map_err(|e| unavailable(e.to_string()))?;
    }
    Ok(diff_owner)
}

/// A canonical fingerprint of every old VirtualState field. HashMap insertion
/// order never enters the commitment. The UTXO diff is bound in BOTH directions;
/// checking the virtual multiset alone would not authenticate its parent base.
/// This is local storage binding, not a new header field or work credit.
pub(crate) fn virtual_binding(profile: Gc2Profile, state: &VirtualState) -> StoreResult<Hash64> {
    let limit = profile.manifest().history.max_merge_groups as usize;
    let max_edges = profile.manifest().history.max_parent_edges as usize;
    if state.parents.len() > max_edges
        || state.ghostdag_data.mergeset_blues.len() > limit
        || state.ghostdag_data.mergeset_reds.len() > limit
        || state.ghostdag_data.blues_anticone_sizes.len() > limit
        || state.mergeset_rewards.len() > limit
        || state.mergeset_non_daa.len() > limit
        || state.accepted_tx_ids.len() > profile.manifest().history.max_accepted_transactions as usize
    {
        return Err(invalid("GC2 captured virtual collections exceed the pinned profile"));
    }
    let _diff_owner = reserve_virtual_diff(state)?;
    let scratch =
        limit.checked_mul(64 + 8).and_then(|n| n.checked_mul(3)).ok_or_else(|| unavailable("GC2 virtual binding scratch overflow"))?;
    let _scratch = kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(scratch as u64)
        .map_err(|e| unavailable(e.to_string()))?;
    let mut hash =
        Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/local-virtual-binding/v1").chain_update(profile.id().as_byte_slice());
    fn hashes(hash: &mut Sha3_512, values: impl ExactSizeIterator<Item = Hash64>) {
        hash.update((values.len() as u64).to_le_bytes());
        for value in values {
            hash.update(value.as_byte_slice());
        }
    }
    hashes(&mut hash, state.parents.iter().copied());
    hash.update(state.ghostdag_data.blue_score.to_le_bytes());
    hash.update(state.ghostdag_data.blue_work.to_le_bytes());
    hash.update(state.ghostdag_data.selected_parent.as_byte_slice());
    hashes(&mut hash, state.ghostdag_data.mergeset_blues.iter().copied());
    hashes(&mut hash, state.ghostdag_data.mergeset_reds.iter().copied());
    let mut anticone = state.ghostdag_data.blues_anticone_sizes.iter().collect::<Vec<_>>();
    anticone.sort_unstable_by_key(|(block, _)| block.as_bytes());
    hash.update((anticone.len() as u64).to_le_bytes());
    for (block, size) in anticone {
        hash.update(block.as_byte_slice());
        hash.update((*size as u64).to_le_bytes());
    }
    hash.update(state.daa_score.to_le_bytes());
    hash.update(state.bits.to_le_bytes());
    hash.update(state.past_median_time.to_le_bytes());
    hash.update(state.multiset.clone().finalize().as_byte_slice());
    for entries in [&state.utxo_diff.add, &state.utxo_diff.remove] {
        let mut multiset = MuHash::new_with_scheme(state.multiset.scheme());
        for (outpoint, entry) in entries {
            multiset.add_utxo(outpoint, entry);
        }
        hash.update((entries.len() as u64).to_le_bytes());
        hash.update(multiset.finalize().as_byte_slice());
    }
    hashes(&mut hash, state.accepted_tx_ids.iter().copied());
    let mut rewards = state.mergeset_rewards.iter().collect::<Vec<_>>();
    rewards.sort_unstable_by_key(|(block, _)| block.as_bytes());
    hash.update((rewards.len() as u64).to_le_bytes());
    for (block, reward) in rewards {
        hash.update(block.as_byte_slice());
        hash.update(reward.subsidy.to_le_bytes());
        hash.update(reward.total_fees.to_le_bytes());
        hash.update(reward.finality_fees.to_le_bytes());
        hash.update(reward.script_public_key.version().to_le_bytes());
        hash.update((reward.script_public_key.script().len() as u64).to_le_bytes());
        hash.update(reward.script_public_key.script());
    }
    let mut non_daa = state.mergeset_non_daa.iter().copied().collect::<Vec<_>>();
    non_daa.sort_unstable_by_key(|block| block.as_bytes());
    hashes(&mut hash, non_daa.into_iter());
    Ok(Hash64::from_bytes(hash.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }
    fn row() -> Gc2VirtualSidecarV1 {
        Gc2VirtualSidecarV1 {
            version: 1,
            protocol_profile: h(1),
            network: h(2),
            genesis: h(3),
            ledger_tip: h(4),
            secure_head: h(5),
            parent_palw_commitment: h(6),
            parent_utxo_commitment: h(7),
            parent_evm_commitment: Hash64::default(),
            effective_order: h(8),
            virtual_binding: h(9),
            certified_index: h(10),
            generation: 1,
        }
    }
    #[test]
    fn gc2_fixed_sidecar_codec_rejects_unknown_trailing_and_zero_identity() {
        let value = row();
        let bytes = value.encode().unwrap();
        assert_eq!(bytes.len(), 722);
        assert_eq!(Gc2VirtualSidecarV1::decode(&bytes).unwrap(), value);
        assert!(Gc2VirtualSidecarV1::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut extra = bytes.to_vec();
        extra.push(0);
        assert!(Gc2VirtualSidecarV1::decode(&extra).is_err());
        let mut unknown = bytes;
        unknown[8] = 2;
        assert!(Gc2VirtualSidecarV1::decode(&unknown).is_err());
        let mut zero = value;
        zero.ledger_tip = Hash64::default();
        assert!(zero.encode().is_err());
        let mut generation = value;
        generation.generation = 0;
        assert!(generation.encode().is_err());
    }
    #[test]
    fn gc2_link_codec_binds_actual_inner_root_and_parent_opening() {
        use kaspa_consensus_core::{config::params::DEVNET_PARAMS, header::Header};
        let parent = Header::new_finalized(1, Default::default(), h(11), h(12), h(13), 14, 15, 16, 0, 17, 18u64.into(), 19, h(20))
            .with_palw_state_root(h(21));
        let stored = Gc2StoredLinkV2 {
            version: 2,
            record: Gc2LinkRecord {
                version: 1,
                profile: h(1),
                block: h(2),
                parent: parent.hash,
                parent_palw_commitment: h(10),
                utxo_commitment: h(4),
                ordered_acceptance_root: h(5),
            },
            parent_inner_root: h(10),
            parent_daa: parent.daa_score,
            parent_blue: parent.blue_score,
            leaf_len: 0,
            leaf: [0; PARENT_LEAF_CAP],
        };
        let bytes: [u8; GC2_LINK_BYTES] = encode_fixed(LINK_MAGIC, &stored).unwrap();
        assert_eq!(bytes.len(), 828);
        let decoded = decode_link(&bytes, h(2)).unwrap();
        assert_eq!(decoded, stored);
        assert_eq!(decoded.verify_parent(&DEVNET_PARAMS, &parent, h(10)).unwrap(), h(10));
        assert!(decoded.verify_parent(&DEVNET_PARAMS, &parent, h(22)).is_err());
        let mut wrong = decoded.clone();
        wrong.record.parent_palw_commitment = h(23);
        assert!(wrong.verify_parent(&DEVNET_PARAMS, &parent, h(10)).is_err());
        wrong = decoded.clone();
        wrong.parent_blue += 1;
        assert!(wrong.verify_parent(&DEVNET_PARAMS, &parent, h(10)).is_err());
        let mut old_tag = bytes;
        old_tag[..8].copy_from_slice(b"MSKGCL01");
        assert!(decode_link(&old_tag, h(2)).is_err());
        let mut padding = bytes;
        *padding.last_mut().unwrap() = 1;
        assert!(decode_link(&padding, h(2)).is_err());
        assert!(decode_link(&bytes[..bytes.len() - 1], h(2)).is_err());
        assert!(decode_link(&bytes, h(3)).is_err());
    }
    #[test]
    fn gc2_staging_is_invisible_until_the_enclosing_database_batch_commits() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = |create| {
            kaspa_database::prelude::ConnBuilder::default()
                .with_files_limit(10)
                .with_db_path(dir.path().to_path_buf())
                .with_create_if_missing(create)
                .build()
                .unwrap()
        };
        let db = open(true);
        let store = DbGc2LedgerStore::new(db.clone());
        let mut batch = WriteBatch::default();
        let first = row();
        store.stage_virtual(&mut batch, &first.into()).unwrap();
        assert!(store.virtual_record().unwrap().is_none());
        drop(batch);
        assert!(store.virtual_record().unwrap().is_none());
        let mut batch = WriteBatch::default();
        store.stage_virtual(&mut batch, &first.into()).unwrap();
        db.write(batch).unwrap();
        assert_eq!(store.virtual_record().unwrap(), Some(first.into()));
        let mut changed = first;
        changed.generation += 1;
        changed.protocol_profile = h(11);
        assert!(store.stage_virtual(&mut WriteBatch::default(), &changed.into()).is_err());
        changed = first;
        changed.generation += 2;
        assert!(store.stage_virtual(&mut WriteBatch::default(), &changed.into()).is_err());
        drop(store);
        drop(db);
        let restored = DbGc2LedgerStore::new(open(false));
        assert_eq!(restored.virtual_record().unwrap(), Some(first.into()));
    }

    #[test]
    fn gc2_publication_upgrade_preserves_generation_and_refuses_confirmation_downgrade() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let db = kaspa_database::prelude::ConnBuilder::default()
            .with_files_limit(10).with_db_path(dir.path().to_path_buf()).with_create_if_missing(true).build().unwrap();
        let store = DbGc2LedgerStore::new(db.clone());
        let legacy = row();
        let mut batch = WriteBatch::default();
        store.stage_virtual(&mut batch, &legacy.into()).unwrap();
        db.write(batch).unwrap();
        assert_eq!(store.virtual_record().unwrap().unwrap().confirmed_head(), None);
        let mut next = legacy;
        next.generation = 2;
        let v2 = Gc2VirtualSidecarV2 { base: next, confirmed_head: h(12) };
        let mut discarded = WriteBatch::default();
        store.stage_virtual(&mut discarded, &v2.into()).unwrap();
        drop(discarded);
        assert_eq!(store.virtual_record().unwrap(), Some(legacy.into()));
        let mut batch = WriteBatch::default();
        store.stage_virtual(&mut batch, &v2.into()).unwrap();
        db.write(batch).unwrap();
        let restored = store.virtual_record().unwrap().unwrap();
        assert_eq!(restored, v2.into());
        assert_eq!(restored.confirmed_head(), Some(h(12)));
        let mut downgrade = next;
        downgrade.generation = 3;
        assert!(store.stage_virtual(&mut WriteBatch::default(), &downgrade.into()).is_err());
        assert_eq!(store.virtual_record().unwrap(), Some(v2.into()));
    }
}
