//! Public P2 replay ballots, independent of the four TB1 release seats.
use super::super::{funding::bounded_packet, retain_once};
use super::*;
use kaspa_consensus_core::{
    palw_gc2::{
        attestation::{GateCAssignment, PositiveVote},
        certificate::{self, CertificateEnvelope},
        profile::Gc2Profile,
    },
    palw_native_resource_v1::reserve_native_pending_requests_v1,
};
use misaka_palw_remote::tb1_exposure::gc2_panel_vote::SignedPanelVoteV2;
use std::io::{Error, ErrorKind};
#[derive(Clone, Copy)]
pub(super) struct Ballot {
    view: View,
    profile: Hash64,
    slot: Hash64,
    original: Hash64,
    selection: Hash64,
    seed: Hash64,
    panel: Hash64,
    packet: Hash64,
}

pub(super) const TAG: &[u8; 4] = b"TGC6";
pub(in crate::palw_tb1_holder) const FEE_NAME: &str = "gc2-panel-c1.packet";
pub(super) const VOTE_BYTES: usize = 4 * 64 + 4627;
fn invalid(s: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, s)
}
fn unavailable(s: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::WouldBlock, s.to_string())
}
fn name(original: Hash64, selection: Hash64, seed: Hash64, panel: Option<Hash64>) -> String {
    let mut hash = blake2b_simd::Params::new().hash_length(32).to_state();
    hash.update(b"MISAKA/PALW/local/p2-outbox/v1")
        .update(original.as_byte_slice())
        .update(selection.as_byte_slice())
        .update(seed.as_byte_slice());
    if let Some(panel) = panel {
        hash.update(panel.as_byte_slice());
    }
    format!("gc2-panel-{}-{}.borsh", if panel.is_some() { "vote" } else { "c1" }, hash.finalize().to_hex())
}
fn check_vote(assignment: &GateCAssignment<'_>, original: Hash64, now: u64, v: &SignedPanelVoteV2) -> io::Result<()> {
    if (v.original, v.selection, v.seed_certificate) != (original, assignment.selection_id(), assignment.seed_certificate()) {
        return Err(invalid("GC2 positive vote belongs to a different Original, selection or seed"));
    }
    let req = assignment
        .positive_vote_request(now, v.panel)
        .map_err(|_| invalid("GC2 positive Panel is outside its selected assignment"))?;
    req.verify_signature(&ml_dsa_87::MLDSA87Signature::new(v.signature)).map_err(|_| invalid("invalid GC2 positive replay signature"))
}
fn store_vote(root: &Path, assignment: &GateCAssignment<'_>, original: Hash64, now: u64, v: &SignedPanelVoteV2) -> io::Result<()> {
    check_vote(assignment, original, now, v)?;
    let path = name(v.original, v.selection, v.seed_certificate, Some(v.panel));
    if let Some(bytes) = bounded_packet(&root.join(&path), VOTE_BYTES)? {
        let saved: SignedPanelVoteV2 = borsh::from_slice(&bytes)?;
        if saved.panel != v.panel {
            return Err(invalid("GC2 retained voter differs from its key"));
        }
        return check_vote(assignment, original, now, &saved);
    }
    retain_once(root, &path, &borsh::to_vec(v)?)
}
fn collect(
    root: &Path,
    profile: Gc2Profile,
    assignment: &GateCAssignment<'_>,
    original: Hash64,
    now: u64,
) -> io::Result<Option<Vec<u8>>> {
    let selection = assignment.selection_id();
    let seed = assignment.seed_certificate();
    let path = name(original, selection, seed, None);
    if let Some(raw) = bounded_packet(&root.join(&path), profile.manifest().certification.max_certificate_bytes as usize)? {
        let frame = CertificateEnvelope::read(profile, &raw).map_err(|_| invalid("invalid retained GC2 C1 frame"))?;
        frame.verify_observed(profile, assignment).map_err(|_| invalid("GC2 retained C1 quorum differs from selected assignment"))?;
        return Ok(Some(raw));
    }
    let mut votes = BTreeMap::new();
    for panel in assignment.assigned_panels() {
        let id = panel.panel_id;
        if votes.contains_key(&id) {
            continue;
        }
        let Some(raw) = bounded_packet(&root.join(name(original, selection, seed, Some(id))), VOTE_BYTES)? else { continue };
        let vote: SignedPanelVoteV2 = borsh::from_slice(&raw)?;
        if id != vote.panel {
            return Err(invalid("GC2 retained vote changes selected Panel"));
        }
        if (vote.original, vote.selection, vote.seed_certificate) != (original, selection, seed) {
            return Err(invalid("retained GC2 ballot changes its scope"));
        }
        votes.insert(id, ml_dsa_87::MLDSA87Signature::new(vote.signature));
    }
    let rows: Vec<_> = votes.iter().map(|(id, sig)| PositiveVote { panel_id: *id, signature: sig }).collect();
    let Some(bytes) =
        certificate::encode_active_quorum(profile, assignment, now, &rows).map_err(|_| invalid("invalid canonical P2 C1 quorum"))?
    else {
        return Ok(None);
    };
    retain_once(root, &path, &bytes)?;
    Ok(Some(bytes))
}
/// Runs before ordinary fee construction and again on each process restart.
/// Never requests fee authority or feeds an observation into the selected ledger.
pub(in crate::palw_tb1_holder) fn checked_frame(
    root: &Path,
    native: &dyn ConsensusApi,
    view: View,
    slot: Hash64,
    profile: Gc2Profile,
) -> io::Result<Option<(Hash64, Vec<u8>)>> {
    let now = native.get_header(view.0).map_err(io::Error::other)?.daa_score;
    let _lease = reserve_native_pending_requests_v1(u64::from(profile.manifest().certification.max_certificate_bytes) * 6)
        .map_err(unavailable)?;
    let mut result = None;
    native.palw_gc2_with_gate_c_assignment_v1(view.0, slot, &mut |freeze, assignment| {
        if freeze.profile().id() != profile.id() || freeze.work().registration_slot_key != slot {
            return Err(invalid("GC2 collector differs from selected P2 profile or slot"));
        }
        result =
            collect(root, profile, assignment, freeze.subject().original_id, now)?.map(|bytes| (freeze.history().original, bytes));
        Ok(())
    })?;
    handover_votes::current(native, view.0, view.1)?;
    Ok(result)
}
impl Worker {
    pub(super) fn receive_c1(
        &mut self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        settings: &Settings,
        mut stream: TimedStream,
    ) -> io::Result<()> {
        if !matches!(settings, Settings::Follow(_)) {
            return Err(invalid("P2 ballot transport inactive"));
        }
        let mut protocol = [0; 64];
        let mut slot = [0; 64];
        stream.read_exact(&mut protocol)?;
        stream.read_exact(&mut slot)?;
        let profile = self
            .profile
            .filter(|p| p.id().as_bytes() == protocol && p.manifest().version == 2)
            .ok_or_else(|| invalid("inactive P2 positive ballot profile"))?;
        let _lease = reserve_native_pending_requests_v1((VOTE_BYTES * 4) as u64).map_err(unavailable)?;
        let mut raw = vec![0; VOTE_BYTES];
        stream.read_exact(&mut raw)?;
        let vote: SignedPanelVoteV2 = borsh::from_slice(&raw)?;
        let now = native.get_header(view.0).map_err(io::Error::other)?.daa_score;
        let slot = Hash64::from_bytes(slot);
        let found = native.palw_gc2_with_gate_c_assignment_v1(view.0, slot, &mut |freeze, assignment| {
            if freeze.profile().id() != profile.id() || freeze.work().registration_slot_key != slot {
                return Err(invalid("P2 ballot slot or profile differs"));
            }
            handover_votes::current(native, view.0, view.1)?;
            store_vote(root, assignment, freeze.subject().original_id, now, &vote)
        })?;
        if !found {
            return Err(unavailable("P2 positive ballot has no paid selected replay assignment"));
        }
        handover_votes::current(native, view.0, view.1)?;
        self.sessions.acknowledge(native, view, stream)
    }
    pub(super) fn poll_c1(&mut self, native: &dyn ConsensusApi, view: View, root: &Path, settings: &Settings) -> io::Result<()> {
        let Some(params) = self.c1_params.as_ref() else { return Ok(()) };
        let Some(profile) = self.profile.filter(|p| p.manifest().version == 2) else { return Ok(()) };
        let Settings::Follow(directory) = settings else { return Ok(()) };
        // The vote is already signed and its send was charged. Reopen
        // only the exact saved vote and paid assignment. Never ask the
        // replay worker to create another vote to finish a connection.
        if let Some(dial) = self.sessions.ballots.next(&mut self.ballot_dials)? {
            let key = dial.key;
            if !same_history(native, key.view, view)? || profile.id() != key.profile
                || dial.address == directory.listen || !directory.endpoints.values().any(|p| *p == dial.address) {
                return Ok(());
            }
            let _lease = reserve_native_pending_requests_v1((VOTE_BYTES * 4) as u64).map_err(unavailable)?;
            let path = name(key.original, key.selection, key.seed, Some(key.panel));
            let Some(raw) = bounded_packet(&root.join(path), VOTE_BYTES)? else { return Ok(()) };
            if wire_id(&raw) != key.packet { return Err(invalid("C1 retained ballot changed during connect")); }
            let vote: SignedPanelVoteV2 = borsh::from_slice(&raw)?;
            let now = native.get_header(view.0).map_err(io::Error::other)?.daa_score;
            let found = native.palw_gc2_with_gate_c_assignment_v1(view.0, key.slot, &mut |freeze, assignment| {
                if freeze.profile().id() != key.profile || freeze.work().registration_slot_key != key.slot {
                    return Err(invalid("C1 original assignment changed during connect"));
                }
                check_vote(assignment, freeze.subject().original_id, now, &vote)
            })?;
            if !found { return Ok(()); }
            return self.sessions.ballots.send(dial, &[TAG, key.profile.as_byte_slice(), key.slot.as_byte_slice(), &raw],
                || handover_votes::current(native, view.0, view.1));
        }
        let mut page = None;
        native.palw_tb1_read_schedule_state(view.0, view.0, &mut |state| {
            page = Some(state.gc2_certified_panel_slots_after_v2(view.0, self.c1_after, 1)?);
            Ok(())
        })?;
        let (slots, next) = page.ok_or_else(|| unavailable("P2 assignment discovery unavailable"))?;
        let ordinal = self.c1_cycle;
        self.c1_after = next;
        if next.is_none() {
            self.c1_cycle = self.c1_cycle.wrapping_add(1);
        }
        let Some(slot) = slots.first().copied() else { return Ok(()) };
        if self.c1_authority.is_none() {
            self.c1_authority = Some(crate::palw_tb1_holder::worker_authority::Authority::open(root, params)?);
        }
        let authority = self.c1_authority.as_mut().unwrap();
        let local = authority.poll(native, params, view.0, slot, root);
        if let Ok(Some(vote)) = &local {
            let now = native.get_header(view.0).map_err(io::Error::other)?.daa_score;
            let found = native.palw_gc2_with_gate_c_assignment_v1(view.0, slot, &mut |freeze, assignment| {
                if freeze.profile().id() != profile.id() || freeze.work().registration_slot_key != slot {
                    return Err(invalid("C1 local ballot belongs to a different paid assignment"));
                }
                handover_votes::current(native, view.0, view.1)?;
                store_vote(root, assignment, freeze.subject().original_id, now, vote)
            })?;
            if !found { return Err(unavailable("C1 assignment disappeared before relay")); }
        }
        // Remote votes can form a quorum even when this node's local model is unavailable.
        let observe = (|| -> io::Result<()> {
            if let Some((original, bytes)) = checked_frame(root, native, view, slot, profile)? {
                native.gc2_submit_certificate_v1(original, &bytes)?;
            }
            Ok(())
        })();
        let Some(vote) = local? else { return observe };
        let peers: BTreeSet<_> = directory.endpoints.values().copied().filter(|p| *p != directory.listen).collect();
        if peers.is_empty() {
            return observe;
        }
        let peer = peers.iter().nth(ordinal % peers.len()).unwrap();
        let lane = ordinal % 4;
        if self.ballot_dials.busy(lane) || self.sessions.ballots.busy(lane) { return observe; }
        let key = Ballot { view, profile: profile.id(), slot, original: vote.original, selection: vote.selection,
            seed: vote.seed_certificate, panel: vote.panel, packet: wire_id(&borsh::to_vec(&vote)?) };
        handover_votes::current(native, view.0, view.1)?;
        if !authority.reserve_send(root, profile.id(), slot, &vote, kaspa_core::time::unix_now())? {
            return observe;
        }
        handover_votes::current(native, view.0, view.1)?;
        self.ballot_dials.start(key, lane, *peer, TIMEOUT, self.wake.clone())?;
        observe
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn p2_vote_and_c1_paths_bind_the_full_fork_and_fit_native_filenames() {
        let h = Hash64::from_u64_word;
        let names = [
            name(h(1), h(2), h(3), None),
            name(h(1), h(2), h(3), Some(h(4))),
            name(h(1), h(2), h(5), Some(h(4))),
            name(h(1), h(6), h(3), Some(h(4))),
            name(h(7), h(2), h(3), Some(h(4))),
            name(h(1), h(2), h(3), Some(h(8))),
        ];
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), names.len());
        assert!(names.iter().all(|n| n.len() < 255 && !n.contains('/')));
        let vote = SignedPanelVoteV2 { original: h(1), selection: h(2), seed_certificate: h(3), panel: h(4), signature: [0; 4627] };
        let raw = borsh::to_vec(&vote).unwrap();
        assert_eq!(raw.len(), VOTE_BYTES);
        assert!(borsh::from_slice::<SignedPanelVoteV2>(&raw[..VOTE_BYTES - 1]).is_err());
    }
}
