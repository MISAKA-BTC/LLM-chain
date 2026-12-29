//! Bounded anti-entropy for complete GC2 observations. Missing native history
//! stays pending and is retried on a later inventory cycle, never raw credit.
use crate::{flow_context::FlowContext, flow_trait::Flow};
use kaspa_consensus_core::palw_gc2::{
    certificate::check_envelope_shape,
    relay::{CertificateFrameV1, CertificateLocatorV1, INVENTORY_LIMIT},
};
use kaspa_hashes::Hash64;
use kaspa_p2p_lib::{IncomingRoute, Router, common::ProtocolError, make_message, pb::{self, kaspad_message::Payload}};
use std::{sync::Arc, time::{Duration, Instant}};
mod notice;
const PACE: Duration = Duration::from_millis(250);
const TIMEOUT: Duration = Duration::from_secs(5);

pub struct Gc2CertificateFlow {
    ctx: FlowContext,
    router: Arc<Router>,
    incoming: IncomingRoute,
    notices: Option<notice::NoticeQueue>,
}
impl Gc2CertificateFlow {
    pub fn new(ctx: FlowContext, router: Arc<Router>, incoming: IncomingRoute) -> Self {
        let notices=Some(notice::NoticeQueue::new(&ctx,&router));
        Self { ctx, router, incoming, notices }
    }
    async fn send_frame(&self, frame: CertificateFrameV1) -> Result<(), ProtocolError> {
        let (original, bytes, owner) = frame.into_parts();
        self.router.enqueue_with_resources(make_message!(Payload::Gc2CertificateBroadcast,
            pb::Gc2CertificateBroadcastMessage { original_block:original.as_bytes().to_vec(),certificate:bytes,..Default::default() }), vec![Box::new(owner)]).await
    }
}
fn hash(bytes: &[u8]) -> Option<Hash64> { Some(Hash64::from_bytes(bytes.try_into().ok()?)) }
fn read_inventory(profile: Hash64, expected: Hash64, raw: &pb::Gc2CertificateInventoryMessage)
    -> Option<([CertificateLocatorV1; INVENTORY_LIMIT], usize)> {
    if hash(&raw.protocol_profile)? != profile || hash(&raw.after_certificate_id)? != expected
        || raw.entries.len() > INVENTORY_LIMIT*128 || !raw.entries.len().is_multiple_of(128)
        || (!raw.complete && raw.entries.is_empty()) { return None; }
    let mut out=[CertificateLocatorV1::default();INVENTORY_LIMIT];
    let mut prior=expected;
    for (i, entry) in raw.entries.chunks_exact(128).enumerate() {
        let id=hash(&entry[..64])?; let original=hash(&entry[64..])?;
        if id<=prior || original==Hash64::default() { return None; }
        out[i]=CertificateLocatorV1 { certificate_id:id,original_block:original }; prior=id;
    }
    Some((out,raw.entries.len()/128))
}
// Presence drives transport only. A durable local row can still await a
// historical parent after restart. Retry it on the next inventory cycle
// without discarding independent missing Finals on either side of it.
fn missing_frames(
    page: &[CertificateLocatorV1],
    mut present: impl FnMut(Hash64) -> std::io::Result<bool>,
) -> std::io::Result<([CertificateLocatorV1; INVENTORY_LIMIT], usize)> {
    use std::io::ErrorKind;
    if page.len() > INVENTORY_LIMIT {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut missing = [CertificateLocatorV1::default(); INVENTORY_LIMIT];
    let mut count = 0;
    for &item in page {
        match present(item.certificate_id) {
            Ok(false) => {
                missing[count] = item;
                count += 1;
            }
            Ok(true) => (),
            Err(reason) if matches!(reason.kind(), ErrorKind::WouldBlock | ErrorKind::NotFound) => (),
            Err(reason) => return Err(reason),
        }
    }
    Ok((missing, count))
}

fn completes_request(expected: CertificateLocatorV1, original: Hash64, verified: Hash64) -> bool {
    expected.original_block == original && expected.certificate_id == verified
}

#[async_trait::async_trait]
impl Flow for Gc2CertificateFlow {
    fn router(&self) -> Option<Arc<Router>> { Some(self.router.clone()) }
    async fn start(&mut self) -> Result<(), ProtocolError> {
        let profile=self.ctx.isolated_gc2_profile();
        let mut tick=tokio::time::interval(PACE);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut served=Instant::now().checked_sub(TIMEOUT).unwrap();
        let mut verified_at=served;
        let mut notices=self.notices.take().expect("GC2 flow starts once");
        let mut certificate_turn=false;
        let mut cursor=Hash64::default();
        let mut page_wait:Option<(Hash64,Instant)>=None;
        let mut frame_wait:Option<(CertificateLocatorV1,Instant)>=None;
        let mut pending=[CertificateLocatorV1::default();INVENTORY_LIMIT];
        let (mut count,mut next)=(0usize,0usize);
        let mut next_cycle=Instant::now();
        let mut next_request_at=Instant::now();
        loop {
            tokio::select! {
                _=tick.tick()=>{
                    let Some(profile)=profile else { continue };
                    let prior=verified_at;
                    let awaiting=frame_wait.is_some_and(|(_,at)| at.elapsed()<TIMEOUT);
                    let can_request=self.router.queued_outgoing_messages_v1()<2 && Instant::now()>=next_request_at;
                    notices.poll(self,&mut verified_at,awaiting || (certificate_turn && next<count && can_request)).await;
                    if next<count && verified_at!=prior { certificate_turn=true; }
                    if self.router.queued_outgoing_messages_v1()>=2 || Instant::now()<next_request_at { continue; }
                    if let Some((_,at))=frame_wait {
                        if at.elapsed()<TIMEOUT { continue; }
                        // Retry unavailable history in the next full inventory cycle.
                        frame_wait=None; next+=1;
                    }
                    if let Some((_,at))=page_wait {
                        if at.elapsed()<TIMEOUT { continue; }
                        page_wait=None;
                    }
                    if next<count {
                        // Don't elicit a response while the shared verification
                        // pace would immediately discard it.
                        if verified_at.elapsed()<PACE { continue; }
                        let id=pending[next].certificate_id;
                        self.router.enqueue(make_message!(Payload::Gc2CertificateRequest,
                            pb::Gc2CertificateRequestMessage { protocol_profile:profile.id().as_bytes().to_vec(),certificate_id:id.as_bytes().to_vec() })).await?;
                        frame_wait=Some((pending[next],Instant::now()));
                        certificate_turn=false;
                    } else if Instant::now()>=next_cycle {
                        self.router.enqueue(make_message!(Payload::Gc2CertificateInventoryRequest,
                            pb::Gc2CertificateInventoryRequestMessage { protocol_profile:profile.id().as_bytes().to_vec(),
                                after_certificate_id:cursor.as_bytes().to_vec(),limit:INVENTORY_LIMIT as u32 })).await?;
                        page_wait=Some((cursor,Instant::now()));
                    }
                }
                message=self.incoming.recv()=>{
                    let message=message.ok_or(ProtocolError::ConnectionClosed)?;
                    let Some(profile)=profile else { continue };
                    match message.payload {
                        Some(Payload::Gc2CertificateInventory(raw))=>{
                            let Some((expected,_))=page_wait else { continue };
                            let Some((entries,len))=read_inventory(profile.id(),expected,&raw) else { continue };
                            let Some(permit)=self.ctx.palw_prefix_history().try_public_read_v1() else { continue };
                            let session=self.ctx.consensus().unguarded_session();
                            let presence=session.spawn_blocking(move|c|{
                                let _permit=permit;
                                missing_frames(&entries[..len], |id| c.gc2_has_certificate_v1(profile.id(),id))
                            }).await;
                            let Ok((missing, missing_count))=presence else { continue };
                            page_wait=None; pending=missing; count=missing_count;next=0;
                            next_request_at=Instant::now()+PACE;
                            cursor=if raw.complete { Hash64::default() } else { entries[len-1].certificate_id };
                            next_cycle=Instant::now()+if raw.complete { TIMEOUT } else { PACE };
                        }
                        Some(Payload::Gc2CertificateBroadcast(raw))=>{
                            let Some(original)=hash(&raw.original_block) else { continue };
                            // A G2FAULT3 notification can only stop the local node after
                            // native replay. It never satisfies a certificate request.
                            if raw.certificate.starts_with(kaspa_consensus_core::palw_gc2::court_v3::notice::PREFIX) {
                                notices.offer(self.ctx.palw_prefix_history(),original,raw,
                                    profile.manifest().certification.max_certificate_bytes as usize,Instant::now());
                                // The next common tick handles native verification.
                                continue;
                            }
                            if verified_at.elapsed()<PACE { continue; }
                            verified_at=Instant::now();
                            if check_envelope_shape(profile,&raw.certificate).is_err() { continue; }
                            let Some(permit)=self.ctx.palw_prefix_history().try_public_read_v1() else { continue };
                            let Ok(frame)=CertificateFrameV1::copy_from(profile,original,&raw.certificate) else { continue };
                            drop(raw);
                            let session=self.ctx.consensus().unguarded_session();
                            let result=session.spawn_blocking(move|c|{
                                let _permit=permit;
                                c.gc2_submit_certificate_v1(frame.original_block(),frame.bytes())
                            }).await;
                            if let Ok(result)=result {
                                if frame_wait.is_some_and(|(expected,_)|completes_request(expected,original,result.certificate_id)) {
                                    frame_wait=None;next+=1;
                                    next_request_at=Instant::now()+PACE;
                                }
                                // Durable new observations appear in the next inventory.
                                // No unbounded per-peer frame fanout or raw-frame credit cache.
                            }
                        }
                        Some(Payload::Gc2CertificateInventoryRequest(raw))=>{
                            if served.elapsed()<PACE || self.router.queued_outgoing_messages_v1()>=2
                                || hash(&raw.protocol_profile)!=Some(profile.id()) || !(1..=16).contains(&raw.limit) { continue; }
                            let Some(after)=hash(&raw.after_certificate_id) else { continue };
                            served=Instant::now();
                            let Some(permit)=self.ctx.palw_prefix_history().try_public_read_v1() else { continue };
                            let session=self.ctx.consensus().unguarded_session();
                            let result=session.spawn_blocking(move|c|{
                                let _permit=permit;c.gc2_certificate_inventory_v1(profile.id(),after,raw.limit as u8)
                            }).await;
                            let Ok(page)=result else { continue };
                            if page.len as usize>INVENTORY_LIMIT { return Err(ProtocolError::Other("local GC2 inventory exceeded bounds")); }
                            let Ok(owner)=kaspa_consensus_core::palw_native_resource_v1::reserve_native_pending_requests_v1(u64::from(page.len)*128) else { continue };
                            let mut entries=Vec::with_capacity(page.len as usize*128);
                            for entry in &page.entries[..page.len as usize] {
                                entries.extend_from_slice(entry.certificate_id.as_byte_slice());
                                entries.extend_from_slice(entry.original_block.as_byte_slice());
                            }
                            if let Some(owner)=&owner { owner.materialized_v1(); }
                            self.router.enqueue_with_resources(make_message!(Payload::Gc2CertificateInventory,
                                pb::Gc2CertificateInventoryMessage { protocol_profile:profile.id().as_bytes().to_vec(),
                                    after_certificate_id:after.as_bytes().to_vec(),entries,complete:page.complete }),vec![Box::new(owner)]).await?;
                        }
                        Some(Payload::Gc2CertificateRequest(raw))=>{
                            if served.elapsed()<PACE || self.router.queued_outgoing_messages_v1()>=2
                                || hash(&raw.protocol_profile)!=Some(profile.id()) { continue; }
                            let Some(id)=hash(&raw.certificate_id) else { continue };
                            served=Instant::now();
                            let Some(permit)=self.ctx.palw_prefix_history().try_public_read_v1() else { continue };
                            let session=self.ctx.consensus().unguarded_session();
                            let result=session.spawn_blocking(move|c|{
                                let _permit=permit;c.gc2_certificate_frame_v1(profile.id(),id)
                            }).await;
                            if let Ok(Some(frame))=result { self.send_frame(frame).await?; }
                        }
                        _=>{}
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u8) -> Hash64 { Hash64::from_bytes([n;64]) }
    fn page() -> pb::Gc2CertificateInventoryMessage {
        let mut entries=Vec::new();
        for (id,original) in [(h(2),h(12)),(h(3),h(13))] {
            entries.extend_from_slice(id.as_byte_slice());entries.extend_from_slice(original.as_byte_slice());
        }
        pb::Gc2CertificateInventoryMessage { protocol_profile:h(1).as_bytes().to_vec(),
            after_certificate_id:Hash64::default().as_bytes().to_vec(),entries,complete:false }
    }
    #[test]
    fn restart_waiting_for_one_branch_still_fetches_independent_missing_finals() {
        use std::io::ErrorKind;
        let entries = [2, 3, 4, 5].map(|id| CertificateLocatorV1 { certificate_id: h(id), original_block: h(10 + id) });
        for cause in [ErrorKind::WouldBlock, ErrorKind::NotFound] {
            let (requests, n) = missing_frames(&entries, |id| {
                if id == h(3) { Err(cause.into()) } else { Ok(id == h(5)) }
            }).unwrap();
            assert_eq!(&requests[..n], &[entries[0], entries[2]]);
            // After the initial pair has arrived the next cycle must revisit
            // the missing history, without re-requesting either prior frame.
            let (retried, n) = missing_frames(&entries, |id| Ok(id != h(3))).unwrap();
            assert_eq!(&retried[..n], &[entries[1]]);
        }
        assert!(missing_frames(&entries, |id| {
            if id == h(4) { Err(ErrorKind::InvalidData.into()) } else { Ok(false) }
        }).is_err());
        assert!(missing_frames(&[entries[0]; INVENTORY_LIMIT + 1], |_| panic!("oversize read")).is_err());
    }

    #[test]
    fn certificate_response_requires_the_requested_original_and_verified_id() {
        let (page, _) = read_inventory(h(1), Hash64::default(), &page()).unwrap();
        assert!(completes_request(page[0], h(12), h(2)));
        assert!(!completes_request(page[0], h(13), h(2)));
        assert!(!completes_request(page[0], h(12), h(3)));
    }

    #[test]
    fn gc2_inventory_requires_strict_order_exact_cursor_and_full_entries() {
        let mut raw=page();
        assert_eq!(read_inventory(h(1),Hash64::default(),&raw).unwrap().1,2);
        assert!(read_inventory(h(9),Hash64::default(),&raw).is_none());
        assert!(read_inventory(h(1),h(2),&raw).is_none());
        raw.entries[128..192].copy_from_slice(h(2).as_byte_slice());
        assert!(read_inventory(h(1),Hash64::default(),&raw).is_none());
        raw=page();raw.entries[128..192].copy_from_slice(h(1).as_byte_slice());
        assert!(read_inventory(h(1),Hash64::default(),&raw).is_none());
        raw=page();raw.entries.pop();
        assert!(read_inventory(h(1),Hash64::default(),&raw).is_none());
        raw=page();raw.entries.clear();
        assert!(read_inventory(h(1),Hash64::default(),&raw).is_none());
        raw.complete=true;
        assert_eq!(read_inventory(h(1),Hash64::default(),&raw).unwrap().1,0);
    }
}
