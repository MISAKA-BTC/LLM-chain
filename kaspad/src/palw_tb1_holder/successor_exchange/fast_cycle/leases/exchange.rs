use super::*;
fn encode_consent(proof: &Consent) -> io::Result<Vec<u8>> {
    let raw = borsh::to_vec(proof)?;
    if raw.len() > MAX_CONSENT { return Err(bad("lease consent frame exceeds finite wire bound")); }
    Ok(raw)
}
// Keep only the exact clock and branch, never the owner keys or context.
fn check_send(context: &native::Context, tip: Hash64, epoch: u64)
    -> impl Fn(&dyn ConsensusApi) -> io::Result<()> + Send + Sync + 'static
{
    let (clock, daa) = (context.clock, context.daa);
    move |api| {
        view::current(api, tip, epoch)?;
        clock.recheck(api, Some(daa))
    }
}
fn read_frame(stream:&mut impl Read)->io::Result<Consent> {
    let mut prefix=[0u8;4];stream.read_exact(&mut prefix)?;
    let n=u32::from_be_bytes(prefix)as usize;
    if n==0||n>MAX_CONSENT{return Err(bad("invalid lease consent frame extent"));}
    let mut raw=vec![0u8;n];stream.read_exact(&mut raw)?;borsh::from_slice(&raw)
}
impl LeaseSource {
    pub(super) fn reserve_exchange(
        &self, lease: Hash64, seat: usize, raw: &[u8], recheck: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<bool> {
        let binding=digest(raw);let now=kaspa_core::time::unix_now();
        let mut used=0u16;let mut previous=None;let mut gap=false;
        for i in 0..self.terms.maximum_exchange_attempts_per_peer {
            if let Some(old) = self.send_record(lease, seat, i).read(&self.root, 72)? {
                let(saved,at):(Hash64,u64)=borsh::from_slice(&old)?;
                if gap||saved!=binding||previous.is_some_and(|p|at<p){return Err(bad("lease exchange journal changed or has a gap"));}
                previous=Some(at);used+=1;
            }else{gap=true;}
        }
        if used==self.terms.maximum_exchange_attempts_per_peer{return Ok(false);}
        let backoff=1000u64.checked_shl(u32::from(used.saturating_sub(1))).unwrap_or(u64::MAX).min(30000);
        if previous.is_some_and(|at|now.checked_sub(at).is_none_or(|elapsed|elapsed<backoff)){return Ok(false);}
        // The journal scan can outlive this candidate. A failed check
        // before the debit costs no attempt. Never refund a durable row.
        let record = borsh::to_vec(&(binding, now))?;
        recheck()?;
        self.send_record(lease, seat, used).retain(&self.root, &record)?;
        Ok(true)
    }
    pub fn poll(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64,
        settings:&Settings,key:&MLDSA87KeyPair,new_payload_allowed:bool, wake: &super::super::super::dial::Wake)->io::Result<()> {
        let request = certified::Request::Poll { fresh: new_payload_allowed };
        let Some((attempt,context))=self.draft_native(native,params,tip,epoch,request)? else {
            // No selected mandate can consume the reply. No retry debit is released.
            self.turns.clear_exchange();
            self.dials = Default::default();
            let _ = self.replies.take();
            return Ok(());
        };
        if attempt.lease.version != CycleLeaseV1::CERTIFIED_SUCCESSOR
            && self.exchange_blocked(native, params, tip, epoch, &attempt.lease)? {
            self.dials = Default::default();
            let _ = self.replies.take();
            return Ok(());
        }
        let fresh = !self.attempts.iter().any(|a| a.lease.role_assignment == attempt.lease.role_assignment);
        if fresh && !new_payload_allowed { return Ok(()); }
        if attempt.lease.independent() && !self.terms.allows(context.daa, fresh) { return Ok(()); }
        let Some(local) = self.sign(native, tip, epoch, &attempt, &context, key)? else { return Ok(()) };
        self.retain_peer(&local,&context)?;
        if attempt.seat!=0{return Ok(());}
        let lease = attempt.lease.id();
        let turn = self.turns.exchange(epoch, lease, attempt.lease.version == CycleLeaseV1::CERTIFIED_SUCCESSOR);
        let _ = self.replies.take_if(|peer| !turn.retained(peer.epoch, peer.lease));
        if let Some(reply) = self.replies.take_if(|peer| turn.current(peer.epoch, peer.lease)) {
            let CollectorPeer { epoch: import, lease, seat, .. } = reply.key;
            if import == epoch && lease == attempt.lease.id() {
                match reply.bytes {
                    Ok(raw) => {
                        let proof: Consent = borsh::from_slice(&raw)?;
                        if proof.attempt.lease != attempt.lease || usize::from(proof.attempt.seat) != seat {
                            return Err(bad("peer returned consent for another lease or seat"));
                        }
                        // The current native draft supplied the keys. Funding
                        // reopens all eight signatures and its own candidate.
                        context.recheck(native, tip, epoch)?;
                        self.retain_peer(&proof, &context)?;
                        context.recheck(native, tip, epoch)?;
                    }
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        | io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe) => (),
                    Err(e) => return Err(e),
                }
            }
        }
        let peers=match settings {
            Settings::Pinned(p)if p.successor==attempt.lease.role_assignment&&p.slot==0=>p.peers,
            Settings::Follow(p)=>p.route(&context.workers,key.verification_key.as_slice())?
                .filter(|r|r.0==0).ok_or_else(||bad("lease peers differ from native operational keys"))?.1,
            _=>return Err(bad("lease collector has no authorized peer route")),
        };
        super::super::super::check_peers(&peers)?;
        // Do not interpret a physical slot as a seat, including when a
        // connection established under the preceding lease finishes late.
        self.dials.retain(|(peer, _, _), lane, address| {
            (1..=3).contains(&lane) && (1..=3).contains(&peer.seat) && peer.address == address
                && turn.retained(peer.epoch, peer.lease)
                && (!turn.current(peer.epoch, peer.lease) || peers[peer.seat] == address)
        });
        let mut connected = self.dials.take(|(peer, _, _)| turn.current(peer.epoch, peer.lease));
        let count = if connected.is_some() { 1 } else { 3 };
        for _ in 0..count {
            let (peer, lane) = if let Some(ready) = &connected {
                (ready.key.0, ready.peer)
            } else {
                let seat = self.cursors.next(epoch, lease);
                let peer = CollectorPeer { epoch, lease, seat, address: peers[seat] };
                let Some(lane) = self.free_lane(peer, &turn) else { continue };
                (peer, lane)
            };
            let seat = peer.seat;
            if self.replies.busy(lane) || self.dials.busy(lane) {
                return Err(bad("lease connection slot changed during dispatch"));
            }
            if let Some(raw) = self.peer_record(lease, seat as u8).read(&self.root, MAX_CONSENT)? {
                let saved:Consent=borsh::from_slice(&raw)?;native::verify_seat(&saved,&context)?;
                if saved.attempt.lease!=attempt.lease||usize::from(saved.attempt.seat)!=seat{return Err(bad("retained peer consent changes lease or seat"));}
                continue;
            }
            let payload = encode_consent(&local)?;
            let binding = digest(&payload);
            context.recheck(native, tip, epoch)?;
            let timeout = Duration::from_secs(2);
            if let Some(mut ready) = connected.take() {
                let (_, parent, expected) = ready.key;
                if !selected_ancestor(native, attempt.lease.version, parent, tip)? {
                    return Ok(());
                }
                context.recheck(native, tip, epoch)?;
                if binding != expected { return Err(bad("lease consent changed during connect")); }
                let permit = ready.permit.take().ok_or_else(|| bad("lease connection lost reply reservation"))?;
                let stream = match ready.stream(timeout) {
                    Ok(s) => s,
                    Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock) => return Ok(()),
                    Err(e) => return Err(e),
                };
                let len = (payload.len() as u32).to_be_bytes();
                return self.replies.dispatch(native, stream, [TAG, &len, &payload],
                    Some((lane, peer, permit)), check_send(&context, tip, epoch));
            }
            self.dials.preflight(lane)?;
            let permit = super::super::super::response::Frame::Length { max: MAX_CONSENT, allow_empty: false }.reserve()?;
            if !self.reserve_exchange(lease, seat, &payload, || context.recheck(native, tip, epoch))? { continue; }
            context.recheck(native, tip, epoch)?;
            return self.dials.start_reserved((peer, tip, binding), lane, peer.address, timeout, wake.clone(), Some(permit));
        }
        Ok(())
    }
    pub fn receive(&mut self,native:&dyn ConsensusApi,params:&Params,tip:Hash64,epoch:u64,
        key:&MLDSA87KeyPair,new_payload_allowed:bool,mut stream:TimedStream)->io::Result<()> {
        let peer=read_frame(&mut stream)?;
        let request = certified::Request::Reply { assignment: peer.attempt.lease.role_assignment, fresh: new_payload_allowed };
        let Some((local,context))=self.draft_native(native,params,tip,epoch,request)? else{return Err(io::ErrorKind::WouldBlock.into())};
        if peer.attempt.seat!=0||local.seat==0||peer.attempt.lease!=local.lease {
            return Err(bad("lease exchange does not match the native collector and local seat"));
        }
        native::verify_seat(&peer,&context)?;
        if !new_payload_allowed&&!self.attempts.iter().any(|a|a.lease.role_assignment==local.lease.role_assignment){return Err(io::ErrorKind::WouldBlock.into());}
        let response = self.sign(native, tip, epoch, &local, &context, key)?.ok_or(io::ErrorKind::WouldBlock)?;
        self.retain_peer(&peer,&context)?;self.retain_peer(&response,&context)?;
        let payload = encode_consent(&response)?;
        let len = (payload.len() as u32).to_be_bytes();
        self.replies.dispatch(native, stream, [&len, &payload], None, check_send(&context, tip, epoch))
    }
}
