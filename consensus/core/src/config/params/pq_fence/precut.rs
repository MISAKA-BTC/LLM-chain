//! Isolated pre-cut inventory for ordinary native ML-DSA-87 outpoints.
//! Callers supply independently authenticated base and selected-branch data.
//! These rows do not pay, register an account, or mutate consensus state.

mod checkpoint;
mod scope;
pub use checkpoint::PrecutReplayV1;
pub use scope::{NativeScopeV1, ScopeTotalsV1};

use std::collections::BTreeMap;

use borsh::BorshSerialize;
use kaspa_hashes::{blake2b_512_address_payload, blake2b_512_keyed};
use misaka_pq_auth::{SignaturePolicy, account::AccountPolicy, verify};
use sha3::{Digest, Sha3_512};

use crate::{
    Hash64,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    tx::{TransactionOutpoint, UtxoEntry},
};

pub const RELEASE: &[u8] = b"MISAKA/T12/PQ/precut/old-release/v1";
pub const POSSESSION: &[u8] = b"MISAKA/T12/PQ/precut/new-possession/v1";
const BODY: &[u8] = b"MISAKA/T12/PQ/precut/native-utxo/v1";
const MIGRATED: &[u8] = b"MISAKA/T12/PQ/precut/native-migrated/v1";
const FROZEN: &[u8] = b"MISAKA/T12/PQ/precut/native-frozen/v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, borsh::BorshDeserialize)]
pub struct PrecutPointV1 {
    pub block: Hash64,
    pub daa_score: u64,
    pub utxo_commitment: Hash64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, borsh::BorshDeserialize)]
pub struct PrecutContextV1 {
    pub network: Hash64,
    pub genesis: Hash64,
    pub base: PrecutPointV1,
    pub prior_policy: Hash64,
    pub prior_policy_generation: u64,
    pub first_daa: u64,
    pub last_daa: u64,
    pub cut_daa: u64,
}

/// Observations from authenticated chain state for this acceptance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PrecutAcceptanceV1 {
    pub selected_base: PrecutPointV1,
    pub inclusion: PrecutPointV1,
    pub selected_parent: PrecutPointV1,
    pub prior_policy: Hash64,
    pub prior_policy_generation: u64,
}

/// Readers must resolve the exact parent, including its registry and outstanding
/// locks. None means the required view is unavailable. A known negative
/// answer is distinct from unavailable data.
pub trait PrecutRightsV1 {
    /// Checks that the old script alone governs the output, including any
    /// account registration, reservation or contract lock that restricts it.
    fn source_unencumbered(&self, parent: PrecutPointV1, outpoint: TransactionOutpoint, old_owner: Hash64) -> Option<bool>;

    /// Checks both the destination owner's registration and the use of the key set.
    fn successor_available(&self, parent: PrecutPointV1, new_owner: Hash64, new_keys: Hash64) -> Option<bool>;
}

pub const RIGHTS_UNAVAILABLE: &str = "missing selected precut rights data";
pub const UTXOS_UNAVAILABLE: &str = "missing precut UTXO view";

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize)]
pub struct PrecutConsentV1 {
    pub version: u16,
    pub context: PrecutContextV1,
    pub outpoint: TransactionOutpoint,
    pub old_utxo: Hash64,
    pub old_owner: Hash64,
    pub new_owner: Hash64,
    pub new_keys: Hash64,
    /// Ordinary output rights are immutable. Version 1 supports only generation zero.
    pub right_generation: u64,
    /// Version 1 uses a one-shot nonce per outpoint.
    pub nonce: u64,
    pub expires_daa: u64,
}

impl PrecutConsentV1 {
    pub fn signing_digest(&self) -> Hash64 {
        blake2b_512_keyed(BODY, &borsh::to_vec(self).expect("fixed-size consent serializes"))
    }
}

pub fn old_utxo_commitment(entry: &UtxoEntry) -> Hash64 {
    blake2b_512_keyed(b"MISAKA/T12/PQ/precut/native-source/v1", &borsh::to_vec(entry).expect("UTXO serializes"))
}

pub struct PrecutWitnessV1<'a> {
    pub old_key: &'a [u8],
    pub old_signature: &'a [u8],
    pub new_keys: &'a [u8],
    pub new_signatures: &'a [u8],
}

#[derive(Clone, Debug, Eq, PartialEq, BorshSerialize)]
pub struct PrecutRowV1 {
    pub outpoint: TransactionOutpoint,
    pub original: UtxoEntry,
    pub migration: Option<PrecutConsentV1>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct PrecutResultV1 {
    pub parent: PrecutPointV1,
    pub migration: Hash64,
    pub frozen_assets: Hash64,
    pub migrated_total: u128,
    pub frozen_total: u128,
    pub rows: Vec<PrecutRowV1>,
}

type OutpointKey = ([u8; 64], u32);

fn key(outpoint: TransactionOutpoint) -> OutpointKey {
    (outpoint.transaction_id.as_bytes(), outpoint.index)
}

#[derive(Clone, Debug)]
pub struct PrecutInventoryV1 {
    context: PrecutContextV1,
    accepted: BTreeMap<OutpointKey, (PrecutConsentV1, PrecutPointV1)>,
    // Multiple distinct outpoints can select the same owner and key.
    // Undoing one must not discard a surviving registration constraint.
    successors: BTreeMap<Hash64, (Hash64, usize)>,
    order: Vec<OutpointKey>,
}

impl PrecutInventoryV1 {
    pub fn new(context: PrecutContextV1) -> Result<Self, &'static str> {
        let zero = Hash64::default();
        if [context.network, context.genesis, context.prior_policy, context.base.block, context.base.utxo_commitment].contains(&zero)
            || context.base.daa_score >= context.first_daa
            || context.first_daa > context.last_daa
            || context.last_daa >= context.cut_daa
        {
            return Err("invalid precut context");
        }
        Ok(Self { context, accepted: BTreeMap::new(), successors: BTreeMap::new(), order: Vec::new() })
    }

    /// Apply in ordinary branch acceptance order. A caller must authenticate the
    /// inclusion block, its selected parent, the policy, and base ancestry.
    /// Both lookups address the exact outpoint in the respective UTXO views.
    pub fn accept<'a>(
        &mut self,
        consent: PrecutConsentV1,
        witness: PrecutWitnessV1<'_>,
        view: PrecutAcceptanceV1,
        base_utxo: impl FnOnce(TransactionOutpoint) -> Result<Option<&'a UtxoEntry>, &'static str>,
        selected_utxo: impl FnOnce(TransactionOutpoint) -> Result<Option<&'a UtxoEntry>, &'static str>,
        rights: &impl PrecutRightsV1,
    ) -> Result<(), &'static str> {
        if view.selected_base != self.context.base
            || view.prior_policy != self.context.prior_policy
            || view.prior_policy_generation != self.context.prior_policy_generation
        {
            return Err("wrong selected precut base or policy");
        }
        let inclusion = view.inclusion;
        if consent.version != 1 || consent.context != self.context || consent.right_generation != 0 || consent.nonce != 0 {
            return Err("wrong precut context, version, generation or nonce");
        }
        if inclusion.block == Hash64::default()
            || inclusion.utxo_commitment == Hash64::default()
            || view.selected_parent.block == Hash64::default()
            || view.selected_parent.utxo_commitment == Hash64::default()
            || view.selected_parent.daa_score < self.context.base.daa_score
            || view.selected_parent.block == inclusion.block
            || view.selected_parent.daa_score > inclusion.daa_score
            || !(self.context.first_daa..=self.context.last_daa).contains(&inclusion.daa_score)
            || inclusion.daa_score > consent.expires_daa
            || consent.expires_daa >= self.context.cut_daa
        {
            return Err("outside precut acceptance window");
        }
        let index = key(consent.outpoint);
        if self.accepted.contains_key(&index) {
            return Err("precut nonce already used");
        }
        let old = base_utxo(consent.outpoint).map_err(|_| UTXOS_UNAVAILABLE)?.ok_or("missing base UTXO")?;
        if old.is_coinbase
            || old.amount == 0
            || old.block_daa_score > self.context.base.daa_score
            || selected_utxo(consent.outpoint).map_err(|_| UTXOS_UNAVAILABLE)? != Some(old)
            || p2pkh_mldsa87_payload(&old.script_public_key) != Some(consent.old_owner)
            || old_utxo_commitment(old) != consent.old_utxo
        {
            return Err("precut UTXO or old owner differs");
        }

        if !rights.source_unencumbered(view.selected_parent, consent.outpoint, consent.old_owner).ok_or(RIGHTS_UNAVAILABLE)?
            || !rights.successor_available(view.selected_parent, consent.new_owner, consent.new_keys).ok_or(RIGHTS_UNAVAILABLE)?
            || self.successors.get(&consent.new_owner).is_some_and(|(keys, _)| *keys != consent.new_keys)
        {
            return Err("precut source is encumbered or successor unavailable");
        }

        let (new, _) = AccountPolicy::prepare(self.context.network, consent.new_owner, None, witness.new_keys, false)
            .ok_or("invalid precut successor keys or owner")?;
        if new.key_commitment != consent.new_keys
            || witness.old_key.len() != MLDSA87_PUBKEY_LEN
            || witness.old_signature.len() != MLDSA87_SIGNATURE_LEN
            || witness.new_signatures.len() != misaka_pq_auth::account::SIGNATURE_PAIR_BYTES
            || blake2b_512_address_payload(witness.old_key) != consent.old_owner
        {
            return Err("wrong precut key commitment or signature length");
        }
        let digest = consent.signing_digest();
        if !verify(SignaturePolicy::MlDsa87, witness.old_key, witness.old_signature, digest.as_byte_slice(), RELEASE)
            || !verify(SignaturePolicy::Both, witness.new_keys, witness.new_signatures, digest.as_byte_slice(), POSSESSION)
        {
            return Err("invalid precut consent signatures");
        }
        self.accepted.insert(index, (consent, inclusion));
        self.successors.entry(consent.new_owner).or_insert((consent.new_keys, 0)).1 += 1;
        self.order.push(index);
        Ok(())
    }

    /// Undo only the latest selected consent. A replacement branch must
    /// pass accept again, including both witnesses and both source views.
    pub fn revert(&mut self, inclusion: PrecutPointV1, consent: PrecutConsentV1) -> Result<(), &'static str> {
        let index = key(consent.outpoint);
        if self.order.last() != Some(&index) || self.accepted.get(&index) != Some(&(consent, inclusion)) {
            return Err("precut undo differs from the selected consent");
        }
        let (_, count) = self
            .successors
            .get_mut(&consent.new_owner)
            .filter(|(keys, count)| *keys == consent.new_keys && *count > 0)
            .ok_or("missing precut successor constraint")?;
        *count -= 1;
        if *count == 0 {
            self.successors.remove(&consent.new_owner);
        }
        self.accepted.remove(&index);
        self.order.pop();
        Ok(())
    }

    /// Derive a disjoint partition of the caller's authenticated native scope.
    /// The ancestry predicate includes equality with the selected parent.
    /// The caller must supply the complete scope and distinguish missing data
    /// from an empty ledger before calling. Other rights require their own readers.
    fn finalize(
        &self,
        parent: PrecutPointV1,
        child_daa: u64,
        selected_policy: (Hash64, u64),
        native_utxos: Result<impl IntoIterator<Item = (TransactionOutpoint, UtxoEntry)>, &'static str>,
        is_selected_ancestor: impl Fn(PrecutPointV1) -> bool,
        rights: &impl PrecutRightsV1,
    ) -> Result<PrecutResultV1, &'static str> {
        if parent.block == Hash64::default()
            || parent.utxo_commitment == Hash64::default()
            || parent.daa_score < self.context.base.daa_score
            || parent.daa_score >= self.context.cut_daa
            || child_daa < self.context.cut_daa
            || !is_selected_ancestor(self.context.base)
        {
            return Err("invalid precut parent or crossing");
        }
        let mut entries: Vec<_> = native_utxos.map_err(|_| UTXOS_UNAVAILABLE)?.into_iter().collect();
        entries.sort_unstable_by_key(|(point, _)| key(*point));
        if entries.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err("duplicate precut outpoint");
        }

        let policy_matches = selected_policy == (self.context.prior_policy, self.context.prior_policy_generation);
        let mut migration = Sha3_512::new_with_prefix(MIGRATED);
        let mut frozen = Sha3_512::new_with_prefix(FROZEN);
        let scope = borsh::to_vec(&(self.context, parent, selected_policy)).map_err(|_| "precut parent encoding failed")?;
        migration.update(&scope);
        frozen.update(&scope);
        let mut migrated_count = 0u64;
        let mut frozen_count = 0u64;
        let mut migrated_total = 0u128;
        let mut frozen_total = 0u128;
        let mut rows = Vec::new();
        rows.try_reserve_exact(entries.len()).map_err(|_| "precut result exceeds available workspace")?;
        for (outpoint, original) in entries {
            let index = key(outpoint);
            if original.is_coinbase || original.block_daa_score > parent.daa_score {
                return Err("invalid precut outpoint");
            }
            let old_owner = p2pkh_mldsa87_payload(&original.script_public_key).ok_or("non-P2PKH precut outpoint")?;
            let unencumbered = rights.source_unencumbered(parent, outpoint, old_owner).ok_or(RIGHTS_UNAVAILABLE)?;
            let mut migration_consent = None;
            if let Some((consent, inclusion)) = self.accepted.get(&index) {
                if unencumbered
                    && policy_matches
                    && inclusion.daa_score <= parent.daa_score
                    && parent.daa_score <= consent.expires_daa
                    && is_selected_ancestor(*inclusion)
                    && old_utxo_commitment(&original) == consent.old_utxo
                    && rights.successor_available(parent, consent.new_owner, consent.new_keys).ok_or(RIGHTS_UNAVAILABLE)?
                {
                    migration_consent = Some(*consent);
                }
            }
            let amount = u128::from(original.amount);
            let row = PrecutRowV1 { outpoint, original, migration: migration_consent };
            let bytes = borsh::to_vec(&row).map_err(|_| "precut row encoding failed")?;
            let (hash, count, total) = if migration_consent.is_some() {
                (&mut migration, &mut migrated_count, &mut migrated_total)
            } else {
                (&mut frozen, &mut frozen_count, &mut frozen_total)
            };
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
            *count += 1;
            *total += amount;
            rows.push(row);
        }

        migration.update(migrated_count.to_le_bytes());
        frozen.update(frozen_count.to_le_bytes());
        Ok(PrecutResultV1 {
            parent,
            migration: Hash64::from_bytes(migration.finalize().into()),
            frozen_assets: Hash64::from_bytes(frozen.finalize().into()),
            migrated_total,
            frozen_total,
            rows,
        })
    }
}

/// Executed readings at one selected parent. The caller supplies the full
/// native scope and independently reconciled market output, never descriptor
/// values as substitutes for unavailable readings.
pub struct NativeCrossingV1<'a> {
    pub header: &'a super::Header,
    pub state: &'a super::PalwChainStateV2,
    pub utxo: Hash64,
    pub evm: Hash64,
    pub market: super::MarketCloseV1,
    pub policy: (Hash64, u64),
    pub child_daa: u64,
}

impl super::CheckedFence {
    /// Rebuild only the native partition. Its two roots are *inputs* to a
    /// future all-rights reconciliation, never the full ParentInventoryV1
    /// roots. This method cannot produce a CheckedStep or activate a cut.
    pub fn reconcile_native_precut(
        &self,
        ledger: &PrecutInventoryV1,
        view: NativeCrossingV1<'_>,
        scope: NativeScopeV1,
        selected: impl Fn(PrecutPointV1) -> bool,
        rights: &impl PrecutRightsV1,
    ) -> Result<PrecutResultV1, &'static str> {
        let anchor = self.selected_anchor(view.header, view.state)?;
        if self.parent.anchor != anchor
            || view.child_daa == u64::MAX
            || view.child_daa < self.at
            || ledger.context.cut_daa != self.at
            || ledger.context.network != self.network
            || self.profile.falcon.is_none_or(|s| s.genesis != ledger.context.genesis)
            || view.policy != (self.parent.prior_policy, self.parent.prior_policy_generation)
        {
            return Err("precut ledger or selected parent differs from the approved boundary");
        }
        self.check_retained_receipt(anchor.daa_score, view.state)?;
        self.check_crossing_commitments(view.header, view.utxo, view.evm)?;
        self.check_archived_market(view.state, view.market)?;
        let parent = PrecutPointV1 { block: anchor.block, daa_score: anchor.daa_score, utxo_commitment: view.utxo };
        if !selected(parent) {
            return Err("precut ancestry does not include the selected parent");
        }
        if scope.parent != parent || scope.scheme != self.parent_scheme {
            return Err("precut UTXO scope belongs to a different parent or schedule");
        }
        let totals = scope.totals();
        let rows = scope.rows.ok_or("precut measurement cannot authorize migration")?;
        let result = ledger.finalize(parent, view.child_daa, view.policy, Ok(rows), selected, rights)?;
        if result.rows.len() as u64 != totals.native_count
            || result.migrated_total.checked_add(result.frozen_total) != Some(totals.native_sompi)
        {
            return Err("precut native partition differs from the selected UTXOs");
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
