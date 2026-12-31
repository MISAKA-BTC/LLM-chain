//! Frozen-role votes and release shares use the retained one-shot dealer journal.
//! The existing bounded TGC5 route carries public signatures only.
use super::*;
use kaspa_consensus_core::{
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_tb1::{
        publication::{
            PublicationLimits,
            gc2::{
                GateCPublication,
                freeze_consent::{FREEZE_CONSENT_BYTES, FREEZE_VOTE_BYTES, FreezeConsentStatement, FreezeConsentVote},
            },
        },
        release_batch_carrier as releases,
        vss_public::gc2::{Gc2VssHistory, Gc2VssStage},
    },
};
use std::io::{Error, ErrorKind};
pub(super) const TAG: &[u8; 4] = b"TGC5";
const PUBLIC: u8 = 0;
const READY: u8 = 1;
const VOTE: u8 = 2;
const SHARE: u8 = 3;
const MAX_SHARE: usize = 16 + releases::MAX_SUCCESSOR_PACKET_BYTES;
const MAX_FRAME: usize = 65536;
fn invalid(s: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, s)
}
fn file(slot: Hash64, token: &str) -> String {
    let direct = format!("gc2-{slot}-{token}");
    if direct.len() <= 255 {
        return direct;
    }
    let mut digest = blake2b_simd::Params::new().hash_length(32).to_state();
    digest.update(b"MISAKA/PALW/local/gc2-dealer-file/v1").update(slot.as_byte_slice()).update(token.as_bytes());
    format!("gc2-signed-{}.packet", digest.finalize().to_hex())
}
fn save(root: &Path, slot: Hash64, token: &str, raw: &[u8]) -> io::Result<()> {
    super::super::retain_once(root, &file(slot, token), raw)
}
fn read(root: &Path, slot: Hash64, token: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
    super::super::funding::bounded_packet(&root.join(file(slot, token)), limit)
}
fn ballot(statement: &FreezeConsentStatement, seat: usize) -> io::Result<String> {
    Ok(format!("freeze-{}-{seat}.packet", statement.message()?))
}
fn share(gate: &GateCPublication<'_>, seat: usize) -> String {
    format!("share-{}-{seat}.packet", Hash64::from_bytes(gate.freeze_id()))
}
fn phase_error(why: kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1<Error>) -> Error {
    match why {
        kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Decode(why) => why,
        kaspa_consensus_core::palw_native_resource_v1::NativeDecodeErrorV1::Resource(why) => {
            Error::new(ErrorKind::WouldBlock, why.to_string())
        }
    }
}
fn check_vote<'a>(
    statement: &FreezeConsentStatement,
    keys: &[[u8; 2592]; 4],
    seat: usize,
    raw: &'a [u8],
) -> io::Result<FreezeConsentVote<'a>> {
    if raw.len() != FREEZE_VOTE_BYTES || raw[0] as usize != seat || seat >= 4 {
        return Err(invalid("GC2 freeze vote changes signer"));
    }
    let vote = FreezeConsentVote { seat: raw[0], signature: raw[1..].try_into().map_err(|_| invalid("short GC2 freeze vote"))? };
    statement.check_signature(keys, FreezeConsentVote { seat: vote.seat, signature: vote.signature })?;
    Ok(vote)
}
fn collect_votes(root: &Path, slot: Hash64, statement: &FreezeConsentStatement, keys: &[[u8; 2592]; 4]) -> io::Result<()> {
    if let Some(saved) = read(root, slot, "gc2-consent.packet", FREEZE_CONSENT_BYTES)? {
        statement.verify_certificate(keys, &saved)?;
        return Ok(());
    }
    let mut rows = Vec::with_capacity(3);
    for seat in 0..4 {
        if let Some(raw) = read(root, slot, &ballot(statement, seat)?, FREEZE_VOTE_BYTES)? {
            check_vote(statement, keys, seat, &raw)?;
            rows.push((seat, raw));
            if rows.len() == 3 {
                break;
            }
        }
    }
    if let [a, b, c] = rows.as_slice() {
        let packet = statement.encode_certificate(
            keys,
            [
                check_vote(statement, keys, a.0, &a.1)?,
                check_vote(statement, keys, b.0, &b.1)?,
                check_vote(statement, keys, c.0, &c.1)?,
            ],
        )?;
        save(root, slot, "gc2-consent.packet", &packet)?;
    }
    Ok(())
}
fn raw_share(gate: &GateCPublication<'_>, seat: usize, packet: &[u8]) -> io::Result<Vec<u8>> {
    if packet.len() > MAX_SHARE || seat >= 4 {
        return Err(invalid("invalid GC2 share size or seat"));
    }
    let rows = releases::decode_release_batch(packet, 1, MAX_SHARE).map_err(|_| invalid("invalid GC2 single signed release"))?;
    let row = rows.first().ok_or_else(|| invalid("missing GC2 signed release"))?.view();
    let qual = gate.qualification();
    let key = qual.roster().holder_keys.get(seat).ok_or_else(|| invalid("invalid GC2 release seat"))?;
    if row.row.holder_slot != seat || row.row.context.freeze_id != gate.freeze_id() {
        return Err(invalid("GC2 release changes selected seat or freeze"));
    }
    let mut msg =
        qual.holder_release_message(&row.row, key, MAX_SHARE).map_err(|_| invalid("GC2 release changes qualified shares"))?;
    ml_dsa_87::portable::verify(key, &msg, kaspa_consensus_core::palw_tb1::signatures::RELEASE_CONTEXT, row.signature)
        .map_err(|_| invalid("invalid GC2 release signature"))?;
    msg.extend_from_slice(row.signature.as_slice());
    Ok(msg)
}
fn collect_shares(root: &Path, slot: Hash64, gate: &GateCPublication<'_>) -> io::Result<()> {
    if let Some(saved) = read(root, slot, "gc2-batch.packet", MAX_FRAME)? {
        return gate.verify_sponsor_batch(&saved, MAX_FRAME);
    }
    let mut rows: [Option<Vec<u8>>; 4] = Default::default();
    for (seat, dst) in rows.iter_mut().enumerate() {
        if let Some(raw) = read(root, slot, &share(gate, seat), MAX_SHARE)? {
            *dst = Some(raw_share(gate, seat, &raw)?);
        }
    }
    if rows.iter().filter(|p| p.is_some()).count() >= 3 {
        let limits = PublicationLimits::for_native_batch(MAX_FRAME, gate.qualification())?;
        if let Ok(packet) = releases::assemble_schedule_releases(
            gate.qualification(),
            Hash64::from_bytes(gate.freeze_id()),
            &rows.each_ref().map(|p| p.as_deref()),
            limits,
        ) {
            gate.verify_sponsor_batch(&packet, MAX_FRAME)?;
            save(root, slot, "gc2-batch.packet", &packet)?;
        }
    }
    Ok(())
}
fn signed_name(history: &mut Gc2VssHistory, daa: u64, blue: u64, sender: usize, kind: u8, packet: &[u8]) -> io::Result<String> {
    if history.authenticate_public_carrier(daa, blue, packet).map_err(phase_error)?.is_none() {
        return Err(invalid("GC2 peer service is not a currently authenticated action"));
    }
    let u32at = |at: usize| -> io::Result<u32> {
        Ok(u32::from_be_bytes(packet.get(at..at + 4).and_then(|s| s.try_into().ok()).ok_or_else(|| invalid("short GC2 peer action"))?))
    };
    if kind == PUBLIC && packet.starts_with(b"TB1VSP01") && u32at(140)? as usize == sender {
        let phase = packet[144];
        let dst = if phase < 2 { u32at(145)? } else { 0 };
        return Ok(format!("gc2-vss-{}-{sender}-{phase}-{dst}.packet", u32at(136)?));
    }
    if kind == READY && packet.starts_with(b"TB1RDY01") {
        for dealer in 0..4 {
            if history.verify_retained_ready(packet, dealer, sender).map_err(phase_error)?.is_some() {
                return Ok(format!("gc2-ready-{dealer}-{sender}.packet"));
            }
        }
    }
    Err(invalid("GC2 peer's signer or packet kind differs"))
}

impl Worker {
    pub(super) fn poll_gossip(&mut self, native: &dyn ConsensusApi, view: View, root: &Path, settings: &Settings) -> io::Result<()> {
        if self.grants.is_empty() || !matches!(settings, Settings::Follow(_)) {
            return Ok(());
        }
        let n = self.gossip_cursor;
        self.gossip_cursor = self.gossip_cursor.wrapping_add(1);
        let grant = &self.grants[n % self.grants.len()];
        let slot = grant.round.slot;
        let Some(h) = native.palw_gc2_public_vss_v1(view.0, slot)? else { return Ok(()) };
        let profile = self.profile.ok_or_else(|| invalid("GC2 original profile disappeared"))?.id();
        if h.parent() != view.0 || h.round_ref() != grant.round.round_ref()?.as_bytes() {
            return Err(invalid("GC2 gossip scope differs from native history"));
        }
        let Some(keys) = LocalKeys::load_for(root, std::iter::once(grant), settings)? else { return Ok(()) };
        let Some((seat, peers)) = keys.route(settings, grant)? else { return Ok(()) };
        let roster = grant.holder_verification_keys();
        let plan = DealerPlan {
            protocol_profile: profile,
            round: &grant.round,
            exchange_until_blue: grant.exchange_until_blue,
            roster_keys: &roster,
            channel_keys: &grant.channel_keys,
        };
        let custody = match DealerCustody::resume(root, &plan, seat, &keys.storage) {
            Ok(c) => c,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        handover_votes::current(native, view.0, view.1)?;
        custody.observe_release_branch(native, profile, &keys.storage)?;
        let mut packets = Vec::new();
        let _owner = reserve_native_pending_requests_v1((MAX_FRAME * 8) as u64)
            .map_err(|e| Error::new(ErrorKind::WouldBlock, e.to_string()))?;
        match h.stage() {
            Gc2VssStage::Qualified => {
                let head = native.get_header(view.0).map_err(io::Error::other)?;
                let mut eligible = false;
                native.palw_gc2_with_publication_v1(view.0, slot, &mut |gate| {
                    eligible = gate.release_window().contains(&head.daa_score);
                    Ok(())
                })?;
                if eligible {
                    let signer = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-signing-87.seed"))?);
                    if let Some(packet) = custody.release_packet(native, view.0, view.1, slot, &h, &signer, &keys.storage)? {
                        native.palw_gc2_with_publication_v1(view.0, slot, &mut |gate| {
                            raw_share(gate, seat, &packet)?;
                            let name = share(gate, seat);
                            save(root, slot, &name, &packet)?;
                            collect_shares(root, slot, gate)?;
                            packets.push((SHARE, name));
                            Ok(())
                        })?;
                    }
                } else if native.palw_gc2_freeze_statement_v1(view.0, slot)?.is_some() {
                    let signer = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-signing-87.seed"))?);
                    if let Some((statement, vote)) =
                        custody.freeze_consent_vote(native, view.0, view.1, slot, &signer, &keys.storage)?
                    {
                        let name = ballot(&statement, seat)?;
                        save(root, slot, &name, &vote)?;
                        collect_votes(root, slot, &statement, &grant.holder_keys)?;
                        packets.push((VOTE, name));
                    }
                }
            }
            Gc2VssStage::Ready => {
                for dealer in 0..4 {
                    let name = format!("gc2-ready-{dealer}-{seat}.packet");
                    if read(root, slot, &name, MAX_FRAME)?.is_some() {
                        packets.push((READY, name));
                    }
                }
            }
            stage => {
                let phase = match stage {
                    Gc2VssStage::Complaint => 0,
                    Gc2VssStage::Reveal => 1,
                    Gc2VssStage::Consistent => 2,
                    _ => unreachable!(),
                };
                for dealer in 0..4 {
                    for dst in 0..if phase < 2 { 4 } else { 1 } {
                        let name = format!("gc2-vss-{dealer}-{seat}-{phase}-{dst}.packet");
                        if read(root, slot, &name, MAX_FRAME)?.is_some() {
                            packets.push((PUBLIC, name));
                        }
                    }
                }
            }
        }
        if packets.is_empty() {
            return Ok(());
        }
        let ordinal = (n / self.grants.len()) % (3 * packets.len());
        let peer = (0..4).filter(|p| *p != seat).nth(ordinal % 3).ok_or_else(|| invalid("invalid GC2 peer seat"))?;
        let (kind, name) = &packets[ordinal / 3];
        let Some(packet) = read(root, slot, name, MAX_FRAME)? else { return Ok(()) };
        handover_votes::current(native, view.0, view.1)?;
        let mut stream = TimedStream::new(TcpStream::connect_timeout(&peers[peer], TIMEOUT)?, TIMEOUT)?;
        stream.write_all(TAG)?;
        stream.write_all(profile.as_byte_slice())?;
        stream.write_all(slot.as_byte_slice())?;
        stream.write_all(grant.round.round_ref()?.as_byte_slice())?;
        stream.write_all(&[seat as u8, peer as u8, *kind])?;
        stream.write_all(&(packet.len() as u32).to_le_bytes())?;
        stream.write_all(&packet)?;
        handover_votes::current(native, view.0, view.1)
    }

    pub(super) fn receive_public(
        &self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        settings: &Settings,
        stream: &mut TimedStream,
    ) -> io::Result<()> {
        let mut ids = [[0; 64]; 3];
        let mut route = [0; 3];
        let mut length = [0; 4];
        for id in &mut ids {
            stream.read_exact(id)?;
        }
        stream.read_exact(&mut route)?;
        stream.read_exact(&mut length)?;
        let [profile, slot, round] = ids.map(Hash64::from_bytes);
        let [sender, recipient, kind] = route;
        let sender = usize::from(sender);
        let recipient = usize::from(recipient);
        let bytes = u32::from_le_bytes(length) as usize;
        if sender >= 4
            || recipient >= 4
            || sender == recipient
            || kind > SHARE
            || bytes == 0
            || bytes > MAX_FRAME
            || self.profile.is_none_or(|p| p.id() != profile)
        {
            return Err(invalid("invalid GC2 public packet route"));
        }
        let grant = self.grants.iter().find(|g| g.round.slot == slot).ok_or_else(|| invalid("inactive GC2 peer slot"))?;
        if grant.round.round_ref()? != round {
            return Err(invalid("GC2 peer round differs from selected original"));
        }
        let Some(mut history) = native.palw_gc2_public_vss_v1(view.0, slot)? else {
            return Err(invalid("GC2 public phase unavailable"));
        };
        if history.parent() != view.0 || history.round_ref() != round.as_bytes() {
            return Err(invalid("GC2 peer phase belongs to another original"));
        }
        if !matches!(settings, Settings::Follow(_)) {
            return Err(invalid("GC2 public exchange inactive"));
        }
        let Some(keys) = LocalKeys::load_for(root, std::iter::once(grant), settings)? else {
            return Err(invalid("GC2 peer recipient is not enrolled"));
        };
        if keys.route(settings, grant)?.is_none_or(|(s, _)| s != recipient) {
            return Err(invalid("GC2 packet belongs to another recipient"));
        }
        let _lease =
            reserve_native_pending_requests_v1((8 * bytes) as u64).map_err(|e| Error::new(ErrorKind::WouldBlock, e.to_string()))?;
        let mut packet = vec![0; bytes];
        stream.read_exact(&mut packet)?;
        let head = native.get_header(view.0).map_err(io::Error::other)?;
        let name = match kind {
            PUBLIC | READY if history.stage() != Gc2VssStage::Qualified => {
                signed_name(&mut history, head.daa_score, head.blue_score, sender, kind, &packet)?
            }
            VOTE if history.stage() == Gc2VssStage::Qualified => {
                let statement =
                    native.palw_gc2_freeze_statement_v1(view.0, slot)?.ok_or_else(|| invalid("GC2 native freeze not ready"))?;
                check_vote(&statement, &grant.holder_keys, sender, &packet)?;
                ballot(&statement, sender)?
            }
            SHARE if history.stage() == Gc2VssStage::Qualified => {
                let mut name = None;
                native.palw_gc2_with_publication_v1(view.0, slot, &mut |gate| {
                    if !gate.release_window().contains(&head.daa_score) {
                        return Err(invalid("GC2 peer share outside signed window"));
                    }
                    raw_share(gate, sender, &packet)?;
                    name = Some(share(gate, sender));
                    Ok(())
                })?;
                name.ok_or_else(|| invalid("GC2 paid release unavailable"))?
            }
            _ => return Err(invalid("GC2 peer packet not allowed at this phase")),
        };
        handover_votes::current(native, view.0, view.1)?;
        save(root, slot, &name, &packet)
    }
}
