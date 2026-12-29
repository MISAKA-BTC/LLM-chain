//! Every transport or scoring read reauthenticates the original paid freeze and
//! signatures. No current carrier, wall-clock window or stored frame confers credit.
use super::*;
use super::palw_historical_state_v1::PalwHistoricalViewV1;
mod notice;
mod paid_children;
pub(super) use paid_children::PaidSearches;
use crate::consensus::reader_store_io_error;
use kaspa_consensus_core::palw_gc2::{certificate::{CertificateEnvelope,VerifiedObservedEnvelope,CertificateError},
    credit::observed::ObservedCreditIndex,profile::Gc2Profile,relay::{CertificateFrameV1,CertificateInventoryV1,CertificateSubmitV1}};
use std::io::{self,Error,ErrorKind};
use crate::model::stores::gc2_bootstrap::recovery::availability::{self, Wait};
fn invalid(s:impl std::fmt::Display)->Error {Error::new(ErrorKind::InvalidData,s.to_string())}
fn pending(s:impl std::fmt::Display)->Error {Error::new(ErrorKind::WouldBlock,s.to_string())}
// Only verified work in a bounded slice may schedule a continuation.
// A hint may be absent, but a long accepted path must not be disguised as
// a missing payment by trying unrelated children in the same turn.
fn history_continues(error: &Error) -> bool {
    error.kind() == ErrorKind::WouldBlock && error.get_ref().is_some_and(|cause| {
        cause.is::<super::gc2_history_checked_v1::HistoricalPathTooLong>()
            || cause.is::<super::gc2_ancestry_v1::Gc2RouteContinuationV1>()
            || matches!(cause.downcast_ref::<kaspa_consensus_core::errors::consensus::ConsensusError>(),
                Some(kaspa_consensus_core::errors::consensus::ConsensusError::History(
                    kaspa_consensus_core::errors::consensus::HistoryReadV1::Continue, _)))
    })
}

impl VirtualStateProcessor {
    // Share the native classification without exposing local cursor types
    // on the wire or driving a read inside the classifier.
    pub(crate) fn palw_service_history_continues_v1(&self, error: &Error) -> bool {
        history_continues(error)
    }
}

fn checked_inventory(
    mut page: CertificateInventoryV1,
    mut verify: impl FnMut(Hash64) -> io::Result<Hash64>,
) -> io::Result<CertificateInventoryV1> {
    for index in 0..usize::from(page.len) {
        let item = page.entries[index];
        match verify(item.certificate_id) {
            Ok(original) if original == item.original_block => (),
            Ok(_) => return Err(invalid("GC2 inventory changes original locator")),
            Err(error) if index != 0 && history_continues(&error) => {
                // Send only the authenticated prefix. The existing wire cursor
                // advances to its final ID and retries the outstanding item.
                page.entries[index..].fill(Default::default());
                page.len = index as u8;
                page.complete = false;
                break;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(page)
}

// Never yield a Rayon worker holding the archive lock to unrelated jobs.
// A private pair is shared by all scans. A caller already inside Rayon,
// or a host without worker capacity, uses the original serial path.
fn verification_pair() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    if rayon::current_thread_index().is_some() { return None; }
    POOL.get_or_init(|| {
        if std::thread::available_parallelism().ok()?.get() < 2 { return None; }
        rayon::ThreadPoolBuilder::new().num_threads(2).stack_size(64 << 20)
            .thread_name(|i| format!("gc2-history-{i}")).build().ok()
    }).as_ref()
}

impl VirtualStateProcessor {
    // Linearize the pending check with the ordinary frame writer and
    // virtual publication. In particular do not observe DeleteRange
    // between the synchronous DB write and the in-memory generation swap.
    pub(crate) fn gc2_clean_generation_v1(&self, profile: Gc2Profile, expected: u64) -> io::Result<u64> {
        let archive = self.gc2_certificate_archive.try_lock().ok_or_else(|| pending("GC2 archive busy"))?;
        if self.gc2_replay_pending_v1() || archive.publication_pending(profile).map_err(reader_store_io_error)? {
            return Err(pending("GC2 observations await virtual publication"));
        }
        if self.lkg_virtual_state.load_versioned().0 != expected {
            return Err(crate::model::stores::gc2_bootstrap::recovery::availability::generation_changed("GC2 virtual publication changed during checkpoint read"));
        }
        Ok(expected)
    }

    fn gc2_relay_profile_v1(&self,id:Hash64)->io::Result<Gc2Profile> {
        let profile=self.native_redemption_params_v33.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        if profile.id()!=id {return Err(invalid("GC2 relay profile differs"));}
        Ok(profile)
    }
    fn gc2_observed_from_state_v1<'a>(&self, state:&kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        profile:Gc2Profile,original:Hash64,frame:&CertificateEnvelope<'a>)->io::Result<VerifiedObservedEnvelope<'a>>{
        self.with_carrier_history(state,|native|kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::with_certificate_assignment(
            &self.native_redemption_params_v33,native,state,frame,|freeze,assignment| {
                if freeze.history().original!=original {return Err(invalid("GC2 original block locator differs from actual signed freeze"));}
                frame.authenticate_observed(profile,assignment).map_err(|e|if e==CertificateError::Resource {Wait::Memory.error("GC2 vote verification capacity")}else{invalid(format!("GC2 vote verification: {e:?}"))})
            }))
    }
    pub(crate) fn gc2_authenticate_observed_certificate_v1<'a>(&self,profile:Gc2Profile,original:Hash64,bytes:&'a[u8])->io::Result<VerifiedObservedEnvelope<'a>> {
        self.gc2_authenticate_with_source_v1(profile,original,bytes,None,None).map(|(frame,_)|frame)
    }
    fn gc2_authenticate_with_source_v1<'a>(&self,profile:Gc2Profile,original:Hash64,bytes:&'a[u8],known_id:Option<Hash64>,restore:Option<PalwHistoricalViewV1>)->io::Result<(VerifiedObservedEnvelope<'a>,Hash64)>{
        self.gc2_checked_history_read_v1(|| {
            if bytes.starts_with(kaspa_consensus_core::palw_gc2::certificate::minimal::MAGIC) {
                return self.gc2_authenticate_minimal_history_v1(profile, original, bytes, known_id, restore);
            }
            let frame=CertificateEnvelope::read(profile,bytes).map_err(|why|invalid(format!("GC2 wire: {why:?}")))?;
            let cert=frame.seed_certificate();
            let link=self.gc2_accepted_link_inner_checked_v1(cert)?;
            if link.profile()!=profile.id() || !self.gc2_certificate_ancestor_v1(restore, original,cert)? {return Err(invalid("GC2 original locator or profile differs from CERT history"));}
            // A selected C1 sender proved its release in this exact parent state.
            // This also preserves the independent payment source of an observation
            // learned on a former branch. Missing old hints use ordinary discovery.
            let archive=crate::model::stores::gc2_certificates::DbGc2CertificateArchive::new(self.db.clone());
            // The certificate identity is derived from the Original subject and
            // selection, not the seed reference. Use the caller's known key for
            // archive reads; an initially unknown gossip digest has no lookup key.
            let selected_hint=known_id.map(|id|archive.history_hint(profile,id)).transpose().map_err(reader_store_io_error)?.flatten();
            let paid_hint=archive.paid_release_hint(profile,cert).map_err(reader_store_io_error)?;
            // The paid CERT row exists independently of any C1. First-time gossip
            // can therefore locate the exact accepting state of a former branch.
            for at in [paid_hint,selected_hint].into_iter().flatten() {
                match self.gc2_history_hint_frame_v1(profile,original,cert,at,&frame,restore){
                    Ok(Some(value))=>return Ok((value,at)),
                    Ok(None)=>(),
                    Err(error) if history_continues(&error) || Wait::classify(&error).is_some() => return Err(error),
                    Err(error) if matches!(error.kind(),ErrorKind::NotFound|ErrorKind::WouldBlock)=>(),
                    Err(error)=>return Err(error),
                }
            }
            // An own candidate's service payment is a fact of its accepting child. A
            // durable native poststate from any such branch can reopen the same freeze.
            // Try the current selected tip as well, including delayed payment.
            if let Some(row)=self.lkg_virtual_state.load().gc2_sidecar() {
                if self.gc2_certificate_ancestor_v1(restore, cert,row.ledger_tip)? {
                    let owner=self.palw_certificate_state_v1(row.ledger_tip, restore)?;
                    let paid=owner.state().gc2_retained_gate_c_release(cert)?;
                    if paid.is_some(){
                        let result=self.gc2_observed_from_state_v1(owner.state(),profile,original,&frame);
                        self.check_palw_historical_state_v1(&owner)?;
                        return result.map(|frame|(frame,owner.block()));
                    }
                }
            }
            self.gc2_paid_child_v1(profile, original, cert, &frame, restore)
        })
    }
    fn gc2_authenticate_minimal_history_v1<'a>(
        &self, profile: Gc2Profile, original: Hash64, bytes: &'a [u8], known_id: Option<Hash64>, restore: Option<PalwHistoricalViewV1>,
    ) -> io::Result<(VerifiedObservedEnvelope<'a>, Hash64)> {
        use kaspa_consensus_core::palw_gc2::certificate::minimal::MinimalCertificateEnvelopeV1;
        let frame = MinimalCertificateEnvelopeV1::read(profile, bytes)
            .map_err(|why| invalid(format!("minimal GC2 locator: {why:?}")))?;
        if frame.original_block != original || known_id.is_some_and(|id| id != frame.certificate) {
            return Err(invalid("minimal GC2 locator disagrees with archive identity"));
        }
        let link = self.gc2_accepted_link_inner_checked_v1(frame.history_block)?;
        if link.profile() != profile.id()
            || !self.gc2_certificate_ancestor_v1(restore, original, frame.history_block)? {
            return Err(invalid("minimal GC2 proof is outside the accepted Original lineage"));
        }
        let owner = self.palw_certificate_state_v1(frame.history_block, restore)?;
        if owner.block() != frame.history_block
            || owner.state().last_point().map(|p| p.block) != Some(frame.history_block) {
            return Err(invalid("minimal GC2 history does not open the named accepted state"));
        }
        let confirmed = owner.state().minimal_confirmed_credit(frame.claim)?
            .ok_or_else(|| pending("minimal GC2 six-hour confirmation or native proof unavailable"))?;
        let verified = frame.authenticate(confirmed)
            .map_err(|why| invalid(format!("minimal GC2 proof binding: {why:?}")))?;
        self.check_palw_historical_state_v1(&owner)?;
        Ok((verified, frame.history_block))
    }

    fn gc2_history_hint_frame_v1<'a>(&self,profile:Gc2Profile,original:Hash64,cert:Hash64,at:Hash64,frame:&CertificateEnvelope<'a>,restore:Option<PalwHistoricalViewV1>)
        ->io::Result<Option<VerifiedObservedEnvelope<'a>>> {
        if !self.gc2_certificate_ancestor_v1(restore, cert,at)?{return Ok(None)}
        let owner=self.palw_certificate_state_v1(at, restore)?;
        let has_release=owner.state().gc2_retained_gate_c_release(cert)?.is_some();
        let checked=if has_release{Some(self.gc2_observed_from_state_v1(owner.state(),profile,original,frame)?)}else{None};
        self.check_palw_historical_state_v1(&owner)?;
        Ok(checked)
    }
    pub(crate) fn gc2_observed_index_v1(&self,profile:Gc2Profile)->io::Result<ObservedCreditIndex> {
        self.gc2_checked_history_read_v1(|| {
            if self.gc2_certificate_archive.lock().metadata_count(profile).map_err(reader_store_io_error)? >= 2
                && let Some(pool) = verification_pair()
            {
                match self.gc2_rebuild_observed_v1(profile, Some(pool), None, false) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => (), // release both reservations before retry
                    result => return result,
                }
            }
            match self.gc2_rebuild_observed_v1(profile, None, None, false) {
                Err(e) if history_continues(&e) => {
                    // Use the same freshness guard and retained proof scan on
                    // both archival and pruned nodes with an adopted window.
                    // The failed scan and both reservations have been dropped.
                    self.gc2_restore_index_v1(profile, self.palw_historical_view_checked_v1()?, false)
                }
                result => result,
            }
        })
    }

    // Keep the archive iterator and completed observations in place during
    // a long cold walk. Restarting a scan from row zero can starve a later
    // certificate once earlier routes fill the bounded ancestry cache.
    pub(super) fn gc2_restore_index_v1(&self, profile: Gc2Profile, view: PalwHistoricalViewV1, published_only: bool) -> io::Result<ObservedCreditIndex> {
        self.gc2_recovery_guard_v1(view)?;
        let index = self.gc2_rebuild_observed_v1(profile, None, Some(view), published_only)?;
        self.gc2_recovery_guard_v1(view)?;
        Ok(index)
    }

    fn gc2_checked_observation_v1<'a>(&self, profile: Gc2Profile, id: Hash64, original: Hash64,
        bytes: &'a [u8], restore: Option<PalwHistoricalViewV1>) -> io::Result<VerifiedObservedEnvelope<'a>> {
        let (envelope, _) = self.gc2_authenticate_with_source_v1(profile, original, bytes, Some(id), restore)?;
        if envelope.certificate().certificate_id() != id {
            return Err(invalid("GC2 archive key differs from verified historical certificate"));
        }
        Ok(envelope)
    }

    fn gc2_rebuild_observed_v1(&self, profile: Gc2Profile, pool: Option<&rayon::ThreadPool>, restore: Option<PalwHistoricalViewV1>, published_only: bool)
        -> io::Result<ObservedCreditIndex> {
        use kaspa_consensus_core::palw_gc2::credit::observed::ObservedCreditError;
        fn observed_error(e:ObservedCreditError)->io::Error{match e{
            ObservedCreditError::Resource(why)=>availability::native(why), ObservedCreditError::Limit=>pending("GC2 observed index limit"),
            other=>invalid(format!("GC2 observed index safety fault: {other:?}"))
        }}
        let mut index=ObservedCreditIndex::new(profile).map_err(observed_error)?;
        let mut first: Option<(Hash64, CertificateFrameV1)> = None;
        let mut fail = None;
        let archive = self.gc2_certificate_archive.lock();
        let result = archive.for_each(profile, |id, original, bytes| {
            if published_only && archive.pending_member(profile, id)? { return Ok(()); }
            let checked = (|| -> io::Result<()> {
                if let Some(view) = restore { self.gc2_recovery_guard_v1(view)?; }
                let right = || self.gc2_checked_observation_v1(profile, id, original, bytes, restore);
                if let Some(pool) = pool {
                    // One leased copy plus the borrowed iterator row. Results
                    // enter the index in archive order, never completion order.
                    let Some((key, frame)) = first.take() else {
                        first = Some((id, CertificateFrameV1::copy_from(profile, original, bytes)?));
                        return Ok(());
                    };
                    let left = || self.gc2_checked_observation_v1(profile, key, frame.original_block(), frame.bytes(), None);
                    let (a, b) = pool.install(|| rayon::join(left, right));
                    index.observe(&a?).map_err(observed_error)?;
                    index.observe(&b?).map_err(observed_error)?;
                } else {
                    index.observe(&right()?).map_err(observed_error)?;
                }
                Ok(())
            })();
            if let Err(e) = checked {
                fail = Some(e);
                return Err(StoreError::LocalResourceUnavailable("GC2 observation suspended".into()));
            }
            Ok(())
        });
        if let Some(e) = fail { return Err(e); }
        result.map_err(reader_store_io_error)?;
        if let Some((id, frame)) = first {
            let verified = self.gc2_checked_observation_v1(profile, id, frame.original_block(), frame.bytes(), None)?;
            index.observe(&verified).map_err(observed_error)?;
        }
        Ok(index)
    }
    pub(crate) fn gc2_submit_certificate_v1(&self, original:Hash64,bytes:&[u8])->io::Result<CertificateSubmitV1> {
        let profile=self.native_redemption_params_v33.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let (verified,history)=self.gc2_authenticate_with_source_v1(profile,original,bytes,None,None)?;
        let inserted=self.gc2_certificate_archive.lock().insert_verified(profile,original,history,&verified).map_err(reader_store_io_error)?;
        if inserted { self.request_gc2_resolution(); }
        Ok(CertificateSubmitV1{certificate_id:verified.certificate().certificate_id(),inserted})
    }
    pub(crate) fn gc2_certificate_frame_v1(&self, profile:Hash64,id:Hash64)->io::Result<Option<CertificateFrameV1>>{
        let profile=self.gc2_relay_profile_v1(profile)?;
        let Some(frame)=self.gc2_certificate_archive.lock().get(profile,id).map_err(reader_store_io_error)? else {return Ok(None);};
        let (checked,_)=self.gc2_authenticate_with_source_v1(profile,frame.original_block(),frame.bytes(),Some(id),None)?;
        if checked.certificate().certificate_id()!=id { return Err(invalid("GC2 archived key changes its authenticated certificate")); }
        Ok(Some(frame))
    }
    pub(crate) fn gc2_certificate_inventory_v1(&self, profile:Hash64,after:Hash64,limit:u8)->io::Result<CertificateInventoryV1>{
        let p=self.gc2_relay_profile_v1(profile)?;
        self.gc2_checked_history_read_v1(|| {
            let inventory = self.gc2_certificate_archive.lock().inventory(p, after, limit).map_err(reader_store_io_error)?;
            checked_inventory(inventory, |id| {
                self.gc2_certificate_frame_v1(profile, id)?.map(|frame| frame.original_block())
                    .ok_or_else(|| pending("GC2 archive changed during inventory read"))
            })
        })
    }
}

#[cfg(test)]
mod history_paging_tests {
    use super::*;
    use super::super::gc2_history_checked_v1::HistoricalPathTooLong;

    #[test]
    fn certificate_inventory_resumes_after_verified_prefix_without_empty_pages() {
        let h = Hash64::from_u64_word;
        let mut page = CertificateInventoryV1 { len: 7, ..Default::default() };
        for (i, row) in page.entries[..7].iter_mut().enumerate() {
            row.certificate_id = h(i as u64 + 1);
            row.original_block = h(100 + i as u64);
        }
        let next = || Error::new(ErrorKind::WouldBlock, HistoricalPathTooLong);
        let checked = checked_inventory(page, |id| {
            if id == h(6) { return Err(next()); }
            Ok(h(id.to_le_u64()[7] + 99))
        }).unwrap();
        assert_eq!(checked.len, 5);
        assert!(!checked.complete);
        assert_eq!(checked.entries[4].certificate_id, h(5));
        assert!(checked.entries[5..].iter().all(|row| *row == Default::default()));
        let first = checked_inventory(page, |_| Err(next())).unwrap_err();
        assert!(history_continues(&first));
        for err in [pending(next().to_string()), Error::new(ErrorKind::InvalidData, HistoricalPathTooLong)] {
            assert!(!history_continues(&err));
        }
        for kind in [ErrorKind::InvalidData, ErrorKind::WouldBlock] {
            let result = checked_inventory(page, |id| if id == h(1) { Ok(h(100)) } else { Err(kind.into()) });
            assert_eq!(result.unwrap_err().kind(), kind);
        }
    }
}
