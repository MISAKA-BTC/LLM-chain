use kaspa_consensus_core::block::{BlockTemplate, VirtualStateApproxId};
use kaspa_core::time::unix_now;
use parking_lot::{Mutex, MutexGuard};
use std::sync::Arc;

/// CACHE_LIFETIME indicates the default duration in milliseconds after which the cached data expires.
const DEFAULT_CACHE_LIFETIME: u64 = 1_000;

type Publication = (std::sync::Weak<dyn kaspa_consensus_core::api::ConsensusApi>, u64);

pub(crate) struct Inner {
    // The approximate chain key can repeat across staging swaps.
    publication: Option<Publication>,
    /// Time, in milliseconds, at which the cache was last updated
    last_update_time: u64,

    // Only the holder of ordinary_turn can arm publication. An admission
    // can disarm that particular build without waiting for the builder.
    publish_for: Option<VirtualStateApproxId>,

    /// The optional template
    block_template: Option<Arc<BlockTemplate>>,

    /// Duration in milliseconds after which the cached data expires
    cache_lifetime: u64,
}

impl Inner {
    pub(crate) fn new(cache_lifetime: Option<u64>) -> Self {
        let cache_lifetime = cache_lifetime.unwrap_or(DEFAULT_CACHE_LIFETIME);
        Self { publication: None, publish_for: None, last_update_time: 0, block_template: None, cache_lifetime }
    }

    pub(crate) fn clear(&mut self) {
        self.block_template = None;
    }

    fn retire_expired(&mut self) {
        let now = unix_now();
        // We verify that `now > last update` in order to avoid theoretic clock change bugs
        if now.checked_sub(self.last_update_time).is_none_or(|elapsed| elapsed > self.cache_lifetime) {
            // An unusable cache entry must release its retained reservation
            // before the replacement template asks for capacity.
            self.clear();
        }
    }

    pub(crate) fn get_immutable_cached_template(&mut self) -> Option<Arc<BlockTemplate>> {
        self.retire_expired();
        self.block_template.clone()
    }

    fn matches_publication(&self, publication: &Publication) -> bool {
        self.publication.as_ref().is_some_and(|(owner, generation)| {
            owner.ptr_eq(&publication.0) && *generation == publication.1
        })
    }

    fn observe(&mut self, view: &VirtualStateApproxId) {
        if self.publish_for.as_ref().is_some_and(|pending| pending != view) {
            self.publish_for = None;
        }
        if self.block_template.as_ref().is_some_and(|template| &template.to_virtual_state_approx_id() != view) {
            self.clear();
        } else {
            self.retire_expired();
        }
    }

    pub(crate) fn set_immutable_cached_template(&mut self, block_template: BlockTemplate) -> Arc<BlockTemplate> {
        self.last_update_time = unix_now();
        let block_template = Arc::new(block_template);
        self.block_template = Some(block_template.clone());
        block_template
    }
}

pub(crate) struct BlockTemplateCache {
    ordinary_turn: Mutex<()>,
    exec_turn: Mutex<()>,
    inner: Mutex<Inner>,
}

// Serialization is per lane. Neither the pool nor consensus is consulted
// under inner. There is exactly one ordinary writer from lock to commit,
// so invalidation needs no wrapping generation or unbounded tombstones.
pub(crate) struct OrdinaryBuild<'a> {
    _turn: MutexGuard<'a, ()>,
    inner: &'a Mutex<Inner>,
}

impl OrdinaryBuild<'_> {
    pub(crate) fn bind_publication(&self, publication: Publication) {
        let mut inner = self.inner.lock();
        if !inner.matches_publication(&publication) {
            inner.clear();
            inner.publication = Some(publication);
        }
    }

    pub(crate) fn get_immutable_cached_template(&self) -> Option<Arc<BlockTemplate>> {
        self.inner.lock().get_immutable_cached_template()
    }

    // Local bypass (e.g. a PANEL marker) cannot re-arm an invalidated build.
    pub(crate) fn discard(&self) {
        self.inner.lock().clear();
    }

    pub(crate) fn set_immutable_cached_template(self, template: BlockTemplate) -> Arc<BlockTemplate> {
        let mut inner = self.inner.lock();
        if inner.publish_for.take() == Some(template.to_virtual_state_approx_id()) {
            inner.set_immutable_cached_template(template)
        } else {
            // Only the caller that started this build may keep its result.
            Arc::new(template)
        }
    }
}

impl BlockTemplateCache {
    pub(crate) fn new(cache_lifetime: Option<u64>) -> Self {
        Self { ordinary_turn: Mutex::new(()), exec_turn: Mutex::new(()), inner: Mutex::new(Inner::new(cache_lifetime)) }
    }

    // Invalidate the cached template so a freshly admitted tx is included on the next
    // get_block_template. Used by tests, the EVM submit path, and the kaspa-pq
    // DNS-finality (E4/§6.2) attestation-admission path — when a subnetwork-0x11
    // `StakeAttestationShard` is accepted into the mempool, the cached (possibly
    // near-empty) template must be dropped so the next template re-runs the
    // selection-loop classifier and picks up the fresh shard instead of serving a
    // stale template for up to the cache lifetime.
    pub(crate) fn clear(&self) {
        let mut inner = self.inner.lock();
        inner.publish_for = None;
        inner.clear();
    }

    pub(crate) fn lock(&self, view: VirtualStateApproxId) -> OrdinaryBuild<'_> {
        let turn = self.ordinary_turn.lock();
        let mut inner = self.inner.lock();
        inner.observe(&view);
        inner.publish_for = Some(view);
        OrdinaryBuild { _turn: turn, inner: &self.inner }
    }

    // Called inside the current-instance pin. Never wait for either lane,
    // consult consensus or drop the last template owner under that guard.
    // The caller releases the temporary Arc before selecting any EXEC rows.
    pub(crate) fn try_current_exec(
        &self,
        view: VirtualStateApproxId,
        deadline: Option<std::time::Instant>,
        publication: Publication,
    ) -> Option<(MutexGuard<'_, ()>, Option<Arc<BlockTemplate>>)> {
        let turn = self.exec_turn.try_lock()?;
        let mut inner = self.inner.try_lock()?;
        if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
            return None;
        }
        let previous = inner.block_template.clone();
        if !inner.matches_publication(&publication) {
            // Even an unchanged approximate key can belong to a different
            // DB or generation. Disarm a delayed ordinary writer as well.
            inner.publish_for = None;
            inner.clear();
        } else {
            inner.observe(&view);
        }
        Some((turn, previous))
    }

    // No backlog of expired rounds. A live ordinary template keeps its own
    // resource reservation, an expired or displaced one must release it.
    pub(crate) fn try_exec(&self, view: VirtualStateApproxId, deadline: Option<std::time::Instant>) -> Option<MutexGuard<'_, ()>> {
        let turn = self.exec_turn.try_lock()?;
        let mut inner = match deadline {
            Some(end) => self.inner.try_lock_until(end)?,
            None => self.inner.lock(),
        };
        if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
            return None;
        }
        inner.observe(&view);
        Some(turn)
    }
}

#[cfg(test)]
mod owner_lifetime_tests {
    use super::*;
    use kaspa_consensus_core::{
        block::MutableBlock,
        coinbase::MinerData,
        config::params::MAINNET_PARAMS,
        tx::{ScriptPublicKey, scriptvec},
    };

    // Only Arc ownership is under test; this is not a coinbase acceptance or
    // quota fixture. The retained allocation owner lives inside BlockTemplate.
    fn template() -> BlockTemplate {
        BlockTemplate::new(
            MutableBlock::new((&MAINNET_PARAMS.genesis).into(), vec![]),
            MinerData::new(ScriptPublicKey::new(0, scriptvec![0x51]), vec![]),
            false,
            vec![],
            0,
            0,
            MAINNET_PARAMS.genesis.hash,
            vec![],
            vec![],
            vec![],
        )
    }

    fn invalidate_clock(cache: &mut Inner, rollback: bool) {
        // No sleeps or wall-clock boundary race: epoch zero has expired, and
        // u64::MAX is strictly after every practical unix millisecond clock.
        cache.cache_lifetime = 0;
        cache.last_update_time = if rollback { u64::MAX } else { 0 };
    }

    #[test]
    fn template_key_never_crosses_identical_generations_of_distinct_instances() {
        use kaspa_consensus_core::api::ConsensusApi;
        struct Instance;
        impl ConsensusApi for Instance {}
        let first: Arc<dyn ConsensusApi> = Arc::new(Instance);
        let next: Arc<dyn ConsensusApi> = Arc::new(Instance);
        let cache = BlockTemplateCache::new(Some(u64::MAX));
        let turn = |owner: &Arc<dyn ConsensusApi>, generation| {
            let build = cache.lock(template().to_virtual_state_approx_id());
            build.bind_publication((Arc::downgrade(owner), generation));
            build
        };
        drop(turn(&first, 5).set_immutable_cached_template(template()));
        assert!(turn(&first, 5).get_immutable_cached_template().is_some());
        assert!(turn(&next, 5).get_immutable_cached_template().is_none());
        drop(turn(&next, 5).set_immutable_cached_template(template()));
        assert!(turn(&next, 6).get_immutable_cached_template().is_none());
    }

    #[test]
    fn exec_releases_only_displaced_reservations_even_when_the_approximate_view_matches() {
        use kaspa_consensus_core::api::ConsensusApi;
        struct Instance;
        impl ConsensusApi for Instance {}
        let first: Arc<dyn ConsensusApi> = Arc::new(Instance);
        let next: Arc<dyn ConsensusApi> = Arc::new(Instance);
        let id = || template().to_virtual_state_approx_id();
        for (owner, generation) in [(&first, 6), (&next, 5)] {
            let cache = BlockTemplateCache::new(Some(u64::MAX));
            let ordinary = cache.lock(id());
            ordinary.bind_publication((Arc::downgrade(&first), 5));
            let retained = ordinary.set_immutable_cached_template(template());
            let weak = Arc::downgrade(&retained);
            drop(retained);
            drop(cache.try_current_exec(id(), None, (Arc::downgrade(&first), 5)).unwrap());
            assert_eq!(weak.strong_count(), 1, "live ordinary allocation disappeared");
            let (_turn, previous) = cache.try_current_exec(id(), None, (Arc::downgrade(owner), generation)).unwrap();
            assert!(cache.lock(id()).get_immutable_cached_template().is_none());
            assert_eq!(weak.strong_count(), 1, "last owner must be released outside the instance pin");
            drop(previous);
            assert!(weak.upgrade().is_none());
        }
    }

    #[test]
    fn exec_disarms_displaced_writer_but_busy_and_expired_turns_change_nothing() {
        use kaspa_consensus_core::api::ConsensusApi;
        struct Instance;
        impl ConsensusApi for Instance {}
        let owner: Arc<dyn ConsensusApi> = Arc::new(Instance);
        let cache = BlockTemplateCache::new(Some(u64::MAX));
        let id = || template().to_virtual_state_approx_id();
        let ordinary = cache.lock(id());
        ordinary.bind_publication((Arc::downgrade(&owner), 2));
        let locked = cache.inner.lock();
        assert!(cache.try_current_exec(id(), None, (Arc::downgrade(&owner), 3)).is_none());
        drop(locked);
        assert!(cache.try_current_exec(id(), Some(std::time::Instant::now()), (Arc::downgrade(&owner), 3)).is_none());
        assert_eq!(Arc::strong_count(&ordinary.set_immutable_cached_template(template())), 2);
        let old = cache.lock(id());
        drop(cache.try_current_exec(id(), None, (Arc::downgrade(&owner), 3)).unwrap());
        assert_eq!(Arc::strong_count(&old.set_immutable_cached_template(template())), 1);
        assert!(cache.lock(id()).get_immutable_cached_template().is_none());
    }

    #[test]
    fn expired_exec_cannot_retire_an_ordinary_view_or_keep_the_producer_turn() {
        let cache = BlockTemplateCache::new(Some(u64::MAX));
        let id = || template().to_virtual_state_approx_id();
        let first = cache.lock(id()).set_immutable_cached_template(template());
        let other = || VirtualStateApproxId::new(13, 0.into(), kaspa_consensus_core::BlockHash::from_u64_word(47));
        let end = std::time::Instant::now();
        let writer = cache.inner.lock();
        assert!(cache.try_exec(other(), Some(end)).is_none());
        drop(writer);
        assert!(cache.try_exec(other(), Some(end)).is_none());
        assert!(cache.try_exec(id(), None).is_some());
        assert!(Arc::ptr_eq(&cache.lock(id()).get_immutable_cached_template().unwrap(), &first));
    }

    #[test]
    fn exec_turn_cannot_replace_the_ordinary_cache_or_queue_behind_it() {
        let cache = BlockTemplateCache::new(Some(u64::MAX));
        let id = || template().to_virtual_state_approx_id();
        let first = cache.lock(id()).set_immutable_cached_template(template());
        let ordinary = cache.lock(id());
        let exec = cache.try_exec(id(), None).unwrap();
        assert!(cache.try_exec(id(), None).is_none());
        assert!(Arc::ptr_eq(&ordinary.get_immutable_cached_template().unwrap(), &first));
        drop(exec);
        assert!(cache.try_exec(id(), None).is_some());
        // Admission retires the cached owner immediately, including while
        // the ordinary builder still holds its turn.
        cache.clear();
        assert_eq!(Arc::strong_count(&first), 1);
        ordinary.discard();
        cache.clear();
        let stale = ordinary.set_immutable_cached_template(template());
        assert_eq!(Arc::strong_count(&stale), 1);
        assert!(cache.lock(id()).get_immutable_cached_template().is_none());
        let fresh = cache.lock(id()).set_immutable_cached_template(template());
        assert_eq!(Arc::strong_count(&fresh), 2);
    }

    #[test]
    fn changed_exec_view_revokes_slow_ordinary_writer_even_after_return_to_same_parent() {
        let cache = BlockTemplateCache::new(Some(u64::MAX));
        let id = || template().to_virtual_state_approx_id();
        let ordinary = cache.lock(id());
        let other = VirtualStateApproxId::new(13, 0.into(), kaspa_consensus_core::BlockHash::from_u64_word(47));
        drop(cache.try_exec(other, None).unwrap());
        drop(cache.try_exec(id(), None).unwrap());
        drop(ordinary.set_immutable_cached_template(template()));
        assert!(cache.lock(id()).get_immutable_cached_template().is_none());
    }

    #[test]
    fn expiry_and_clock_rollback_release_the_final_cached_owner() {
        for rollback in [false, true] {
            let mut cache = Inner::new(None);
            let external = cache.set_immutable_cached_template(template());
            let weak = Arc::downgrade(&external);
            assert_eq!(weak.strong_count(), 2);
            drop(external);
            assert_eq!(weak.strong_count(), 1, "only the cache should still own the template");
            invalidate_clock(&mut cache, rollback);
            assert!(cache.get_immutable_cached_template().is_none());
            assert!(cache.block_template.is_none());
            assert!(weak.upgrade().is_none(), "an unusable cache must drop its final template/allocation owner");
        }
    }

    #[test]
    fn invalidating_cache_preserves_an_external_template_owner_until_drop() {
        for rollback in [false, true] {
            let mut cache = Inner::new(None);
            let external = cache.set_immutable_cached_template(template());
            let weak = Arc::downgrade(&external);
            invalidate_clock(&mut cache, rollback);
            assert!(cache.get_immutable_cached_template().is_none());
            assert!(cache.block_template.is_none());
            assert_eq!(weak.strong_count(), 1, "an external consumer retains its own lifetime");
            let retained = weak.upgrade().expect("cache invalidation cannot destroy an external owner's template");
            assert!(Arc::ptr_eq(&retained, &external));
            drop(retained);
            drop(external);
            assert!(weak.upgrade().is_none());
        }
    }
}
