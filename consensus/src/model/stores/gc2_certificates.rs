//! Durable complete certificate archive. Only verified observations may enter;
//! reads remain raw data and every credit reconstruction must reauthenticate them.
use kaspa_consensus_core::{BlockHash, Hash64, palw_gc2::{
    certificate::{check_envelope_shape, VerifiedObservedEnvelope},
    profile::Gc2Profile,
    relay::{CertificateFrameV1, CertificateInventoryV1, CertificateLocatorV1, INVENTORY_LIMIT},
}, palw_native_resource_v1::reserve_native_pending_requests_v1};
use kaspa_database::{prelude::{DB, StoreError, StoreResult}, registry::DatabaseStorePrefixes};
use rocksdb::WriteBatch;
use std::sync::Arc;

const ROW_MAGIC: &[u8; 8] = b"MSKGCAR1";
const META_MAGIC: &[u8; 8] = b"MSKGCM01";
const ROW_HEADER: usize = 206;
fn bad(s: impl Into<String>) -> StoreError { StoreError::DataInconsistency(s.into()) }
fn pending(s: impl Into<String>) -> StoreError { StoreError::LocalResourceUnavailable(s.into()) }
fn prefix(profile: Gc2Profile, tag: u8) -> [u8; 66] {
    let mut bytes = [0; 66];
    bytes[0] = DatabaseStorePrefixes::Gc2CertificateArchiveV1 as u8;
    bytes[1] = tag;
    bytes[2..].copy_from_slice(profile.id().as_byte_slice());
    bytes
}
fn key(profile: Gc2Profile, id: Hash64) -> [u8; 130] {
    let mut bytes = [0; 130];
    bytes[..66].copy_from_slice(&prefix(profile, b'r'));
    bytes[66..].copy_from_slice(id.as_byte_slice());
    bytes
}
fn paid_source_key(scope:Hash64,source:Hash64)->[u8;130]{
    let mut key=[0;130];
    key[0]=DatabaseStorePrefixes::Gc2CertificateArchiveV1 as u8;key[1]=b'p';
    key[2..66].copy_from_slice(scope.as_byte_slice());key[66..].copy_from_slice(source.as_byte_slice());key
}
fn history_key(profile:Gc2Profile,id:Hash64)->[u8;130]{
    let mut bytes=key(profile,id);bytes[1]=b'h';bytes
}
// An insertion is durable before its ordinary virtual publication. Track
// only that difference. This local marker never confers certificate credit.
fn pending_key(profile: Gc2Profile, id: Hash64) -> [u8; 130] {
    let mut k = key(profile, id);
    k[1] = b'd';
    k
}

fn clear_prefix(batch: &mut WriteBatch, prefix: &[u8]) {
    let (start, end) = rocksdb::IterateBounds::into_bounds(rocksdb::PrefixRange(prefix));
    // The family starts with 66, so both bounds exist for every profile.
    batch.delete_range(start.expect("GC2 pending start"), end.expect("GC2 pending end"));
}

fn read_row<'a>(profile: Gc2Profile, id: Hash64, raw: &'a [u8]) -> StoreResult<(BlockHash, &'a [u8])> {
    if raw.len() < ROW_HEADER || raw.len() - ROW_HEADER > profile.manifest().certification.max_certificate_bytes as usize
        || &raw[..8] != ROW_MAGIC || raw[8..10] != 1u16.to_le_bytes()
        || &raw[10..74] != profile.id().as_bytes() || &raw[74..138] != id.as_bytes()
        || id == Hash64::default()
    { return Err(bad("invalid GC2 archive row header")); }
    let original = Hash64::from_bytes(raw[138..202].try_into().unwrap());
    let count = u32::from_le_bytes(raw[202..206].try_into().unwrap()) as usize;
    if original == Hash64::default() || count != raw.len() - ROW_HEADER {
        return Err(bad("invalid GC2 archive locator or frame extent"));
    }
    let frame = &raw[ROW_HEADER..];
    check_envelope_shape(profile, frame).map_err(|_| bad("malformed archived GC2 envelope"))?;
    Ok((original, frame))
}
fn encode_row(profile: Gc2Profile, id: Hash64, original: BlockHash, frame: &[u8]) -> StoreResult<Vec<u8>> {
    let count = u32::try_from(frame.len()).map_err(|_| bad("GC2 frame length overflow"))?;
    let mut raw = Vec::with_capacity(ROW_HEADER + frame.len());
    raw.extend_from_slice(ROW_MAGIC);
    raw.extend_from_slice(&1u16.to_le_bytes());
    raw.extend_from_slice(profile.id().as_byte_slice());
    raw.extend_from_slice(id.as_byte_slice());
    raw.extend_from_slice(original.as_byte_slice());
    raw.extend_from_slice(&count.to_le_bytes());
    raw.extend_from_slice(frame);
    read_row(profile, id, &raw)?;
    Ok(raw)
}

/// A charged owned frame sealed to its original scanner. Raw network/DB rows
/// cannot be attached to an accepted block's archive batch.
pub(crate) struct PreparedSelectedGc2Frame {scope:Hash64,id:Hash64,history:Hash64,frame:CertificateFrameV1,_owner:Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>}
impl PreparedSelectedGc2Frame{
    pub(crate) fn from_verified(profile:Gc2Profile,original:Hash64,history:Hash64,verified:&VerifiedObservedEnvelope<'_>)->std::io::Result<Self>{
        if history==Hash64::default() || profile.id()!=verified.profile(){return Err(std::io::ErrorKind::InvalidData.into());}
        let memory=(std::mem::size_of::<Self>() as u64).checked_mul(4).ok_or(std::io::ErrorKind::WouldBlock)?;
        let owner=reserve_native_pending_requests_v1(memory).map_err(|why|std::io::Error::new(std::io::ErrorKind::WouldBlock,why.to_string()))?;
        let frame=CertificateFrameV1::copy_from(profile,original,verified.bytes())?;
        if let Some(lease)=&owner{lease.materialized_v1();}
        Ok(Self{scope:profile.id(),id:verified.certificate().certificate_id(),history,frame,_owner:owner})
    }
}
/// Mutations are serialized by the owning processor's Mutex. Prefix 66 is not
/// shared with any pruning writer, and credited rows are never silently evicted.
pub(crate) struct DbGc2CertificateArchive {
    db: Arc<DB>,
    validated_count: Option<(Hash64, u32)>,
}
impl DbGc2CertificateArchive {
    pub(crate) fn new(db: Arc<DB>) -> Self { Self { db, validated_count: None } }
    /// Retrieval hint only. A reader independently reopens the exact historical
    /// state, checks its accepted SecurityParent ancestry and verifies all votes.
    pub(crate) fn history_hint(&self,profile:Gc2Profile,id:Hash64)->StoreResult<Option<Hash64>>{
        self.hint_value(history_key(profile,id))
    }
    pub(crate) fn paid_release_hint(&self,profile:Gc2Profile,source:Hash64)->StoreResult<Option<Hash64>>{
        self.hint_value(paid_source_key(profile.id(),source))
    }
    fn stage_first_paid_source(&self,batch:&mut WriteBatch,scope:Hash64,source:Hash64,at:Hash64)->StoreResult<()>{
        if [scope,source,at].contains(&Hash64::default()) || source==at {return Err(bad("invalid paid CERT locator identities"));}
        let key=paid_source_key(scope,source);
        if self.hint_value(key)?.is_none(){batch.put(key,at.as_byte_slice());}
        Ok(())
    }
    fn hint_value(&self,key:[u8;130])->StoreResult<Option<Hash64>>{
        let Some(raw)=self.db.get_pinned(key)? else{return Ok(None)};
        let bytes:[u8;64]=raw.as_ref().try_into().map_err(|_|bad("invalid GC2 certificate history locator width"))?;
        let value=Hash64::from_bytes(bytes);
        if value==Hash64::default(){return Err(bad("empty GC2 certificate history locator"))}
        Ok(Some(value))
    }
    pub(crate) fn publication_pending(&self, profile: Gc2Profile) -> StoreResult<bool> {
        let p = prefix(profile, b'd');
        let mut it = self.db.raw_iterator();
        it.seek(p);
        let found = it.valid() && it.key().ok_or_else(|| bad("missing GC2 pending key"))?.starts_with(&p);
        it.status()?;
        Ok(found)
    }

    pub(crate) fn pending_member(&self, profile: Gc2Profile, id: Hash64) -> StoreResult<bool> {
        match self.db.get_pinned(pending_key(profile, id))? {
            None => Ok(false),
            Some(bytes) if bytes.is_empty() => Ok(true),
            Some(_) => Err(bad("invalid GC2 pending value")),
        }
    }

    pub(crate) fn pending_count(&self, profile: Gc2Profile) -> StoreResult<u32> {
        let limit = self.metadata_count(profile)?;
        let p = prefix(profile, b'd');
        let mut it = self.db.raw_iterator();
        it.seek(p);
        let mut count = 0;
        while it.valid() {
            let k = it.key().ok_or_else(|| bad("missing GC2 pending key"))?;
            if !k.starts_with(&p) { break; }
            if count >= limit || k.len() != 130 || it.value() != Some(&[][..]) {
                return Err(bad("invalid GC2 pending publication inventory"));
            }
            let id = Hash64::from_bytes(k[66..].try_into().unwrap());
            if !self.contains(profile, id)? { return Err(bad("orphan GC2 pending observation")); }
            count += 1;
            it.next();
        }
        it.status()?;
        Ok(count)
    }

    // Caller holds the archive lock and just compared the complete verified
    // scan with the durable count. A dropped virtual batch releases nothing.
    pub(crate) fn stage_publication(&self, batch: &mut WriteBatch, profile: Gc2Profile) -> StoreResult<()> {
        if self.publication_pending(profile)? {
            self.pending_count(profile)?;
            clear_prefix(batch, &prefix(profile, b'd'));
        }
        Ok(())
    }

    pub(crate) fn metadata_count(&self, profile: Gc2Profile) -> StoreResult<u32> {
        let Some(raw) = self.db.get_pinned(prefix(profile, b'm'))? else { return Ok(0) };
        if raw.len() != 14 || &raw[..8] != META_MAGIC || raw[8..10] != 1u16.to_le_bytes() {
            return Err(bad("invalid GC2 certificate archive count"));
        }
        let count = u32::from_le_bytes(raw[10..14].try_into().unwrap());
        if count > profile.manifest().certification.max_observed_certificates {
            return Err(bad("GC2 archive exceeds installed profile capacity"));
        }
        Ok(count)
    }
    pub(crate) fn for_each(&self, profile: Gc2Profile,
        mut visit: impl FnMut(Hash64, BlockHash, &[u8]) -> StoreResult<()>,
    ) -> StoreResult<u32> {
        let p = prefix(profile, b'r');
        let mut it = self.db.raw_iterator();
        it.seek(p);
        let mut count = 0u32;
        while it.valid() {
            let k = it.key().ok_or_else(|| bad("missing GC2 archive key"))?;
            if !k.starts_with(&p) { break; }
            if k.len() != 130 { return Err(bad("invalid GC2 archive key width")); }
            count = count.checked_add(1).ok_or_else(|| bad("GC2 archive count overflow"))?;
            if count > profile.manifest().certification.max_observed_certificates {
                return Err(pending("GC2 archive complete reconstruction exceeds capacity"));
            }
            let id = Hash64::from_bytes(k[66..].try_into().unwrap());
            let (original, frame) = read_row(profile, id, it.value().ok_or_else(|| bad("missing GC2 archive row"))?)?;
            visit(id, original, frame)?;
            it.next();
        }
        it.status()?;
        if count != self.metadata_count(profile)? {
            return Err(bad("GC2 archive rows and atomic count disagree"));
        }
        Ok(count)
    }
    pub(crate) fn insert_verified(&mut self, profile: Gc2Profile, original: BlockHash, history:BlockHash,
        verified: &VerifiedObservedEnvelope<'_>,
    ) -> StoreResult<bool> {
        // The processor authenticated this locator before taking this store lock.
        // It is retrieval data, excluded from semantic certificate identity.
        if verified.profile() != profile.id() || [original,history].contains(&Hash64::default()) {
            return Err(bad("GC2 verified observation has invalid profile or locator"));
        }
        let id = verified.certificate().certificate_id();
        if let Some(raw) = self.db.get_pinned(key(profile, id))? {
            read_row(profile, id, &raw)?;
            if self.history_hint(profile,id)?.is_none(){
                let mut options=rocksdb::WriteOptions::default();options.set_sync(true);
                self.db.put_opt(history_key(profile,id),history.as_byte_slice(),&options)?;
            }
            return Ok(false); // alternate valid subset/carrier remains one certificate
        }
        let count = match self.validated_count {
            Some((p, n)) if p == profile.id() => n,
            _ => { let n = self.for_each(profile, |_, _, _| Ok(()))?; self.validated_count = Some((profile.id(), n)); n }
        };
        if count >= profile.manifest().certification.max_observed_certificates {
            return Err(pending("GC2 certificate archive full; no credited observation may be evicted"));
        }
        // Encoded row, RocksDB WriteBatch copy and its growth envelope.
        let bytes = (verified.bytes().len() as u64).checked_add(ROW_HEADER as u64)
            .and_then(|n| n.checked_mul(3)).and_then(|n| n.checked_add(8192))
            .ok_or_else(|| pending("GC2 archive reservation overflow"))?;
        let owner = reserve_native_pending_requests_v1(bytes).map_err(|e| pending(e.to_string()))?;
        let row = encode_row(profile, id, original, verified.bytes())?;
        let mut meta = [0; 14];
        meta[..8].copy_from_slice(META_MAGIC);
        meta[8..10].copy_from_slice(&1u16.to_le_bytes());
        meta[10..].copy_from_slice(&(count + 1).to_le_bytes());
        let mut batch = WriteBatch::default();
        batch.put(key(profile, id), row);
        batch.put(pending_key(profile, id), []);
        batch.put(history_key(profile,id),history.as_byte_slice());
        batch.put(prefix(profile, b'm'), meta);
        if let Some(owner) = &owner { owner.materialized_v1(); }
        let mut options=rocksdb::WriteOptions::default();options.set_sync(true);
        self.db.write_opt(batch,&options)?;
        self.validated_count = Some((profile.id(), count + 1));
        Ok(true)
    }
    pub(crate) fn stage_paid_release_locations(&self,batch:&mut WriteBatch,profile:Gc2Profile,at:BlockHash,
        debits:&[kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::Gc2StageDebit])
        ->StoreResult<Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>> {
        let count=debits.iter().filter_map(|d|d.paid_certificate_locator()).count();
        if count==0{return Ok(None)}
        // Exact 130-byte DB key + 64-byte value; 3x covers the WriteBatch copy/growth.
        let bytes=(count as u64).checked_mul(3*kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::PAID_CERT_LOCATOR_BYTES).and_then(|v|v.checked_add(4096))
            .ok_or_else(||pending("GC2 certificate payment locator extent overflow"))?;
        let lease=reserve_native_pending_requests_v1(bytes).map_err(|e|pending(e.to_string()))?;
        for (scope,source,accepting) in debits.iter().filter_map(|d|d.paid_certificate_locator()){
            if scope!=profile.id() || accepting!=at || source==at{return Err(bad("GC2 fee debit belongs to a different CERT or block"));}
            self.stage_first_paid_source(batch,scope,source,at)?;
        }
        if let Some(lease)=&lease{lease.materialized_v1();}
        Ok(lease)
    }
    pub(crate) fn stage_selected(&mut self,batch:&mut WriteBatch,p:Gc2Profile,rows:&[PreparedSelectedGc2Frame])
        ->StoreResult<Option<kaspa_consensus_core::palw_native_resource_v1::NativeDemandLeaseV1>> {
        if rows.is_empty(){return Ok(None);}
        if rows.len()>usize::from(p.manifest().certification.max_certificates_per_block){return Err(bad("GC2 selected archive exceeds per-block extent"))}
        let mut count=match self.validated_count{Some((scope,n)) if scope==p.id()=>n,_=>self.for_each(p,|_,_,_|Ok(()))?};
        let before=count;
        let bytes=rows.iter().try_fold(8192u64,|n,r|{
            (r.frame.bytes().len() as u64).checked_add(ROW_HEADER as u64+512)?.checked_mul(3)?.checked_add(n)
        }).ok_or_else(||pending("GC2 selected archive batch capacity overflow"))?;
        let ticket=reserve_native_pending_requests_v1(bytes).map_err(|e|pending(e.to_string()))?;
        for (i,entry) in rows.iter().enumerate(){
            if entry.scope!=p.id(){return Err(bad("GC2 selected archive mixes protocol profiles"));}
            if rows[..i].iter().any(|r|r.id==entry.id){continue;}
            if let Some(prior)=self.db.get_pinned(key(p,entry.id))?{
                read_row(p,entry.id,&prior)?;
                if self.history_hint(p,entry.id)?.is_none(){batch.put(history_key(p,entry.id),entry.history.as_byte_slice());}
                continue;
            }
            count=count.checked_add(1).filter(|n|*n<=p.manifest().certification.max_observed_certificates)
                .ok_or_else(||pending("GC2 selected archive has no retained capacity"))?;
            batch.put(key(p,entry.id),encode_row(p,entry.id,entry.frame.original_block(),entry.frame.bytes())?);
            batch.put(history_key(p,entry.id),entry.history.as_byte_slice());
            batch.put(pending_key(p,entry.id), []);
        }
        if count!=before{
            let mut meta=[0u8;14];meta[..8].copy_from_slice(META_MAGIC);meta[8..10].copy_from_slice(&1u16.to_le_bytes());
            meta[10..].copy_from_slice(&count.to_le_bytes());batch.put(prefix(p,b'm'),meta);
            // The ordinary block owns the write. Both abandoned and successful
            // batches must cause the next writer to reopen the actual durable count.
            self.validated_count=None;
        }
        if let Some(owner)=&ticket{owner.materialized_v1();}
        Ok(ticket)
    }
    pub(crate) fn inventory(&self, profile: Gc2Profile, after: Hash64, limit: u8) -> StoreResult<CertificateInventoryV1> {
        if limit == 0 || limit as usize > INVENTORY_LIMIT { return Err(bad("GC2 inventory limit")); }
        let p = prefix(profile, b'r');
        let mut it = self.db.raw_iterator();
        let seek = key(profile, after);
        it.seek(seek);
        if it.valid() && it.key() == Some(seek.as_slice()) { it.next(); }
        let mut result = CertificateInventoryV1::default();
        while it.valid() {
            let k = it.key().ok_or_else(|| bad("missing GC2 inventory key"))?;
            if !k.starts_with(&p) { break; }
            if k.len() != 130 { return Err(bad("GC2 inventory key width")); }
            if result.len == limit { result.complete = false; break; }
            let id = Hash64::from_bytes(k[66..].try_into().unwrap());
            let (original, _) = read_row(profile, id, it.value().ok_or_else(|| bad("missing GC2 inventory row"))?)?;
            result.entries[result.len as usize] = CertificateLocatorV1 { certificate_id: id, original_block: original };
            result.len += 1;
            it.next();
        }
        it.status()?;
        Ok(result)
    }
    pub(crate) fn contains(&self, profile: Gc2Profile, id: Hash64) -> StoreResult<bool> {
        let Some(raw) = self.db.get_pinned(key(profile, id))? else { return Ok(false) };
        read_row(profile, id, &raw)?;
        Ok(true)
    }
    pub(crate) fn get(&self, profile: Gc2Profile, id: Hash64) -> StoreResult<Option<CertificateFrameV1>> {
        let Some(raw) = self.db.get_pinned(key(profile, id))? else { return Ok(None) };
        let (original, frame) = read_row(profile, id, &raw)?;
        CertificateFrameV1::copy_from(profile, original, frame).map(Some).map_err(|e| {
            if e.kind() == std::io::ErrorKind::WouldBlock { pending(e.to_string()) } else { bad(e.to_string()) }
        })
    }
}

#[cfg(test)]
mod paid_location_tests{
    use super::*;
    #[test]
    fn pending_observations_leave_only_with_their_publication_batch() {
        let dir = kaspa_database::utils::get_kaspa_tempdir();
        let open = || kaspa_database::prelude::ConnBuilder::default().with_files_limit(10)
            .with_db_path(dir.path().to_path_buf()).build().unwrap();
        let db = open();
        let mut insert = WriteBatch::default();
        let mark = [66, b'd', 255, 255, 9];
        let other = [66, b'd', 255, 254, 9];
        let frame = [66, b'r', 255, 255, 9];
        insert.put(mark, []);
        insert.put(other, []);
        insert.put(frame, [1]);
        db.write(insert).unwrap();
        let publish = || {
            let mut batch = WriteBatch::default();
            clear_prefix(&mut batch, &mark[..4]);
            batch.put([64], [2]);
            batch
        };
        drop(publish());
        drop(db);
        let db = open();
        assert!(db.get_pinned(mark).unwrap().is_some());
        assert!(db.get_pinned([64]).unwrap().is_none());
        db.write(publish()).unwrap();
        drop(db);
        let db = open();
        assert!(db.get_pinned(mark).unwrap().is_none());
        assert!(db.get_pinned(other).unwrap().is_some());
        assert_eq!(&*db.get_pinned(frame).unwrap().unwrap(), &[1]);
        assert_eq!(&*db.get_pinned([64]).unwrap().unwrap(), &[2]);
    }

    #[test]
    fn gc2_paid_release_hint_is_atomic_profile_scoped_and_stable_on_other_branches(){
        let h=Hash64::from_u64_word;
        let dir=kaspa_database::utils::get_kaspa_tempdir();
        let open=|create|kaspa_database::prelude::ConnBuilder::default().with_files_limit(10)
            .with_db_path(dir.path().to_path_buf()).with_create_if_missing(create).build().unwrap();
        let db=open(true);let store=DbGc2CertificateArchive::new(db.clone());
        let key=paid_source_key(h(1),h(2));
        assert_eq!((key.len()+64) as u64,kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::PAID_CERT_LOCATOR_BYTES);
        let mut abandoned=WriteBatch::default();store.stage_first_paid_source(&mut abandoned,h(1),h(2),h(3)).unwrap();
        drop(abandoned);assert!(store.hint_value(key).unwrap().is_none());
        let mut batch=WriteBatch::default();store.stage_first_paid_source(&mut batch,h(1),h(2),h(3)).unwrap();
        assert!(store.hint_value(key).unwrap().is_none());db.write(batch).unwrap();
        let mut sibling=WriteBatch::default();store.stage_first_paid_source(&mut sibling,h(1),h(2),h(4)).unwrap();
        assert!(store.stage_first_paid_source(&mut sibling,h(1),h(2),h(2)).is_err());db.write(sibling).unwrap();
        drop(store);drop(db);
        let db=open(false);let cold=DbGc2CertificateArchive::new(db.clone());
        assert_eq!(cold.hint_value(key).unwrap(),Some(h(3)));
        assert!(cold.hint_value(paid_source_key(h(5),h(2))).unwrap().is_none());
        db.put(key,[0u8;63]).unwrap();assert!(cold.hint_value(key).is_err());
    }
}
