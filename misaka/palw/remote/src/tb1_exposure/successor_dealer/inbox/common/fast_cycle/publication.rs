//! Actual repeated-cycle VSS publications from the exact encrypted custody.
use super::*;
use crate::tb1_exposure::signed_original;
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_state_v2::fast_vss::{publication_window, PublicationWindowV1},
    palw_fast_worker_v1::{self as view, CycleSnapshotV1, FastCycleSnapshotV1, RoundSnapshotV1},
    palw_tb1::{fast_cycle_vss as crypto, qualification::Tb1VssEnd},
};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;

fn read(path: &Path, maximum: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() || file.metadata()?.len() > maximum as u64 {
        return Err(invalid("invalid cycle signed packet extent"));
    }
    let mut bytes = Vec::new();
    file.take(maximum as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > maximum {
        return Err(invalid("cycle signed packet grew during read"));
    }
    Ok(Some(bytes))
}

impl DealerCustody<'_> {
    fn signature_once(
        &self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        name: &str,
        message: &[u8],
        domain: &[u8],
        key: &MLDSA87KeyPair,
        authorize: &mut dyn FnMut(&str, &[u8]) -> io::Result<()>,
    ) -> io::Result<Vec<u8>> {
        authorize(name, message)?;
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        if key.verification_key.as_slice() != self.holder_key.as_slice() {
            return Err(invalid("cycle signer differs from original custody"));
        }
        let intent = self.directory.join(format!("{name}.intent"));
        let signed = self.directory.join(format!("{name}.signed"));
        let prior = read(&intent, crypto::MAX_PUBLIC_PACKET_BYTES.max(crypto::READY_PACKET_BYTES))?;
        if prior.as_deref().is_some_and(|p| p != message) {
            return Err(invalid("SigningStateUncertain: cycle intent changed on another branch"));
        }
        if let Some(packet) = read(&signed, message.len() + 4627)? {
            if prior.is_none() || packet.len() != message.len() + 4627 || packet[..message.len()] != *message {
                return Err(invalid("SigningStateUncertain: cycle packet lost its original intent"));
            }
            let sig = MLDSA87Signature::new(packet[message.len()..].try_into().map_err(|_| invalid("bad cycle signature extent"))?);
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&key.verification_key, message, domain, &sig)
                .map_err(|_| invalid("stored cycle signature is invalid"))?;
            signed_original::pin(&self.directory,name,message,&packet)?;
            view::current(native, snapshot.tip, snapshot.import_epoch)?;
            return Ok(packet);
        }
        signed_original::prepare(&self.directory,name,message,prior.is_some())?;
        retain_once(&self.directory, &format!("{name}.intent"), message)?;
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        signed_original::begin(&self.directory,name,message)?;
        let sig =
            kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, message, domain, [0; 32]).map_err(|_| invalid("cycle ML-DSA-87 signing failed"))?;
        let packet = [message, sig.as_slice()].concat();
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&key.verification_key, message, domain, &sig)
            .map_err(|_|invalid("invalid newly signed cycle packet"))?;
        retain_once(&self.directory, &format!("{name}.signed"), &packet)?;
        signed_original::pin(&self.directory,name,message,&packet)?;
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        Ok(packet)
    }

    /// Signed bodies are returned only after the complete immutable packet is
    /// durable. Native accepted rows, not local sends, suppress further work.
    pub fn packets(
        &self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        authorize: &mut dyn FnMut(&str, &[u8]) -> io::Result<()>,
    ) -> io::Result<Vec<(String, Vec<u8>)>> {
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        if self.round != round.round.id()
            || cycle.sequence != round.round.cycle_sequence
            || round.round.profile != snapshot.profile.id()
            || cycle.plan.is_none()
        {
            return Err(invalid("cycle publication differs from accepted original plan"));
        }
        let Some(accepted) = &cycle.accepted else { return Ok(Vec::new()) };
        if accepted.outcome.is_some() || accepted.reclaimed_at.is_some() {
            return Ok(Vec::new());
        }
        let phases = cycle.phases_ms;
        let Some(phase) = (0..4).find(|&p| phases[p + 1] < snapshot.clock.0 && snapshot.clock.0 <= phases[p + 2]) else {
            return Ok(Vec::new());
        };
        let cuts = std::array::from_fn(|i| accepted.cuts[i].map_or(Hash64::default(), |c| c.block));
        let payloads: Vec<_> = round.public.iter().map(|r| r.payload.as_slice()).collect();
        let mut packets = Vec::new();
        let independent = snapshot.lease.lease.independent();
        for dealer in 0..4 {
            if phase < 3 {
                let Some(messages) = self.inspect_holder(dealer, storage, independent, |holder, coeff| {
                    holder.fast_cycle_messages(&snapshot.holder_keys, self.round, cuts, phase as u8, &payloads, coeff)
                })? else { continue };
                for message in messages {
                    let placeholder = [message.as_slice(), &[0; 4627]].concat();
                    let slot = crypto::inspect_public(&placeholder)?.slot;
                    if round.public.iter().any(|row| crypto::inspect_public(&row.payload).is_ok_and(|h| h.slot == slot)) {
                        continue;
                    }
                    let name = format!("public-{dealer}-{}-{phase}-{}", self.seat, slot.destination);
                    let packet = self.signature_once(native, snapshot, &name, &message, crypto::PUBLIC_CONTEXT, key, authorize)?;
                    crypto::verify_public_signature(&snapshot.holder_keys, &packet)?;
                    packets.push((name, packet));
                }
            } else {
                if round.ready.iter().any(|r| {
                    crypto::inspect_ready(&r.payload).is_ok_and(|h| h.dealer as usize == dealer && h.holder as usize == self.seat)
                }) {
                    continue;
                }
                let Some(end) = round.ends.as_ref().and_then(|e| e[dealer]) else { continue };
                let consistent = accepted.cuts[3].ok_or_else(|| invalid("cycle Ready has no accepted Consistent cut"))?;
                let Some(Some((share, local_end))) = self.inspect_holder(dealer, storage, independent, |holder, _| {
                    holder.fast_cycle_ready(&snapshot.holder_keys, self.round, cuts, consistent.blue_score, &payloads)
                })?
                else {
                    continue;
                };
                if local_end != end.end {
                    return Err(invalid("private cycle Ready disagrees with native dealer end"));
                }
                let mut label = b"ready".to_vec();
                label.extend(local_end.end_anchor);
                label.extend(local_end.transcript_root);
                let output = entry(&self.directory, self.round, &label, dealer, self.seat, self.seat);
                save(&output, storage, &Zeroizing::new(share.to_bytes())[..], [share])?;
                let message = crypto::ready_message(self.round, dealer, self.seat, local_end)?;
                let name = format!("ready-{dealer}-{}", self.seat);
                let packet = self.signature_once(native, snapshot, &name, &message, crypto::READY_CONTEXT, key, authorize)?;
                packets.push((name, packet));
            }
        }
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        Ok(packets)
    }

    /// The release owner supplies a native authenticated end from this exact
    /// round. Reading cannot manufacture a missing Ready share or resample it.
    pub fn with_ready_share<T>(
        &self,
        dealer: usize,
        end: Tb1VssEnd,
        storage: &[u8; 32],
        action: impl FnOnce(Tb1Field) -> io::Result<T>,
    ) -> io::Result<T> {
        if dealer >= 4 {
            return Err(invalid("unknown new-cycle Ready dealer"));
        }
        self.open(self.custody_root(), storage, None)?;
        let mut label = b"ready".to_vec();
        label.extend(end.end_anchor);
        label.extend(end.transcript_root);
        let [share] = entry(&self.directory, self.round, &label, dealer, self.seat, self.seat).read::<1>(storage)?;
        action(share)
    }
}

// Original-custody publication continues after Ready through the native
// short-freeze, share-release, and certificate phases.
impl DealerCustody<'_> {
    fn native_publication(
        &self, native: &dyn ConsensusApi, snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1, round: &RoundSnapshotV1,
    ) -> io::Result<PublicationWindowV1> {
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        let mut window = None;
        native.palw_tb1_read_schedule_state(snapshot.tip, snapshot.tip, &mut |state| {
            if window.is_some() { return Err(invalid("publication repeated native state callback")); }
            let (actual, purpose) = state.fast_vss_round(self.round)?
                .ok_or_else(|| invalid("publication has no actual native round"))?;
            if state.last_point() != Some(&snapshot.point) || snapshot.point.block != snapshot.tip
                || cycle.accepted.as_ref() != Some(&actual)
                || actual.round_refs(state)?[purpose as usize] != round.round
                || state.fast_vss_freeze(self.round)? != round.freeze
                || state.fast_vss_short_freeze(self.round)? != round.short_freeze
                || state.fast_vss_releases(self.round)? != round.releases
                || state.fast_vss_review_scope(actual.id())? != cycle.review
                || kaspa_consensus_core::palw_state_v2::fast_vss::role_keys(state, actual.plan.lease)? != snapshot.holder_keys
                || round.round.id() != self.round
                || actual.reclaimed_at.is_some()
            { return Err(invalid("publication differs from exact native freeze, scope, or custody")); }
            let freeze = round.freeze.as_ref().ok_or_else(|| invalid("publication lost native freeze"))?;
            window = Some(publication_window(state, &actual, freeze)?);
            Ok(())
        })?;
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        window.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }

    /// The caller exchanges this one original vote with its consented peers.
    /// A fixed name and Original-scoped custody slot forbid a second freeze
    /// after a branch change. Only pre-sign preparation may resume without signed bytes.
    pub fn short_vote(
        &self, native: &dyn ConsensusApi, snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1, round: &RoundSnapshotV1,
        key: &MLDSA87KeyPair, storage: &[u8; 32],
        authorize: &mut dyn FnMut(&str, &[u8]) -> io::Result<()>,
    ) -> io::Result<Option<Vec<u8>>> {
        use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
        if round.freeze.is_none() || round.short_freeze.is_some() || round.certificate.is_some() { return Ok(None) }
        let window = self.native_publication(native, snapshot, cycle, round)?;
        if window.expired(snapshot.point.daa_score, snapshot.clock) || snapshot.clock.0 > window.short_through {
            return Ok(None);
        }
        let freeze = round.freeze.ok_or_else(|| invalid("short-freeze lost native receipt"))?;
        let mut journal = self.resume_release_journal(storage)?;
        journal.observe_branch(native)?;
        let message = wire::short_message(self.round, freeze.close.block, freeze.freeze);
        let packet = self.signature_once(native, snapshot, "short-freeze-vote", &message, wire::SHORT_DOMAIN, key, authorize)?;
        self.native_publication(native, snapshot, cycle, round)?;
        Ok(Some(packet))
    }

    /// Shares come only from this original encrypted Ready custody after an
    /// accepted three-holder ShortFreeze. Certificate bytes are reconstructed
    /// from the accepted share rows; no local seed or quorum is asserted.
    pub fn release_packets(
        &self, native: &dyn ConsensusApi, snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1, round: &RoundSnapshotV1,
        key: &MLDSA87KeyPair, storage: &[u8; 32],
        authorize: &mut dyn FnMut(&str, &[u8]) -> io::Result<()>,
    ) -> io::Result<Vec<(String, Vec<u8>)>> {
        use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
        if round.freeze.is_none() || round.certificate.is_some() || round.short_freeze.is_none() {
            return Ok(Vec::new());
        }
        let window = self.native_publication(native, snapshot, cycle, round)?;
        if window.expired(snapshot.point.daa_score, snapshot.clock) || snapshot.clock.0 < window.release_from {
            return Ok(Vec::new());
        }
        let freeze = round.freeze.ok_or_else(|| invalid("publication lost native freeze"))?;
        let ready = cycle.accepted.as_ref().and_then(|r| r.ready()).ok_or_else(|| invalid("publication lost original Ready"))?;
        let qualified = ready.rounds[freeze.purpose as usize];
        let mut journal = self.resume_release_journal(storage)?;
        journal.observe_branch(native)?;
        let mut packets = Vec::new();
        if snapshot.clock.0 <= window.release_through
            && !round.releases.iter().any(|r| wire::decode_release(&r.payload).is_ok_and(|r| usize::from(r.holder) == self.seat))
        {
            let mut shares = Vec::new();
            for dealer in (0..4).filter(|d| qualified.dealer_mask & (1 << d) != 0) {
                let end = round.ends.as_ref().and_then(|e| e[dealer])
                    .ok_or_else(|| invalid("release lost accepted qualified dealer end"))?;
                let share = self.with_ready_share(dealer, end.end, storage, Ok)?;
                shares.push((dealer, share));
            }
            let message = wire::release_message(&qualified, freeze.freeze, self.seat as u8, &shares)?;
            let packet = self.signature_once(native, snapshot, "share-release", &message, wire::RELEASE_DOMAIN, key, authorize)?;
            wire::verify_release(&snapshot.holder_keys, &qualified, freeze.freeze, &packet)?;
            packets.push(("share-release".into(), packet));
        }
        if snapshot.clock.0 >= window.certificate_from && round.releases.len() >= 3 {
            let records: Vec<_> = round.releases.iter().map(|r| r.payload.as_slice()).collect();
            let recovered = wire::reconstruct(&qualified, freeze.freeze, &records)?;
            let packet = wire::certificate_payload(self.round, freeze.close.block, freeze.freeze, recovered);
            let name = certificate_slot(&self.directory, &qualified, freeze.close.block, freeze.freeze, &records, &packet)?;
            authorize(name, &packet)?;
            retain_once(&self.directory, &format!("{name}.outbox"), &packet)?;
            packets.push((name.into(), packet));
        }
        self.native_publication(native, snapshot, cycle, round)?;
        Ok(packets)
    }
}

/// Never replace a legacy certificate or an existing action. A branch may
/// select any three of four accepted releases, or all four. Each distinct
/// set must pass the ordinary finite action and carrier funding checks.
fn certificate_slot(
    directory: &Path, qualified: &crypto::QualifiedRoundV1, close: Hash64, freeze: Hash64,
    releases: &[&[u8]], packet: &[u8],
) -> io::Result<&'static str> {
    use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
    let slot = wire::certificate_slot_name(releases)?;
    let (round, block, binding, recovered) = wire::certificate_header(packet)?;
    if (round, block, binding) != (qualified.round, close, freeze) || wire::reconstruct(qualified, freeze, releases)? != recovered {
        return Err(invalid("certificate differs from the selected releases"));
    }
    // A changed seed or consumer is never a reason to open another slot.
    let mut legacy = false;
    for name in ["certificate", "certificate-012", "certificate-013", "certificate-023", "certificate-123", "certificate-4"] {
        let intent = read(&directory.join(format!("{name}.intent")), wire::CERTIFICATE_BYTES)?;
        let saved = read(&directory.join(format!("{name}.outbox")), wire::CERTIFICATE_BYTES)?;
        if saved.is_some() && (name != "certificate" || intent.is_some()) && saved != intent {
            return Err(invalid("SigningStateUncertain: certificate differs from retained intent"));
        }
        let Some(old) = intent.or(saved) else { continue };
        let (r, b, f, result) = wire::certificate_header(&old)?;
        if (r, b, f, result.seed) != (round, block, binding, recovered.seed)
            || (name == slot && old != packet)
            || (releases.len() == 4 && old != packet && !wire::superseded_certificate(qualified, close, freeze, releases, &old)?)
        {
            return Err(invalid("SigningStateUncertain: certificate changes original custody"));
        }
        if name == "certificate" && old == packet { legacy = true; }
    }
    let name = if legacy { "certificate" } else { slot };
    retain_once(directory, &format!("{name}.intent"), packet)?;
    Ok(name)
}

#[test]
fn certificate_extension_never_replaces_the_first_intent_or_legacy_outbox() {
    use kaspa_consensus_core::palw_tb1::{fast_cycle_release as wire, Tb1Field};
    let h = Hash64::from_u64_word;
    let qualified = crypto::QualifiedRoundV1 {
        round: h(1), ready_cut: h(2), ready_blue: 3, qual_root: h(4), roster_root: h(5), dealer_mask: 7,
    };
    let (close, freeze) = (h(6), h(7));
    let releases: [Vec<u8>; 4] = std::array::from_fn(|i| {
        let shares: Vec<_> = (0..3).map(|dealer| {
            let mut b = [0; 66];
            b[65] = (i + 8 + dealer) as u8;
            (dealer, Tb1Field::from_bytes(&b).unwrap())
        }).collect();
        let mut row = wire::release_message(&qualified, freeze, i as u8, &shares).unwrap();
        let actor = ml_dsa_87::generate_key_pair([31 + i as u8; 32]);
        let sig = ml_dsa_87::sign(&actor.signing_key, &row, wire::RELEASE_DOMAIN, [0; 32]).unwrap();
        row.extend_from_slice(sig.as_slice());
        row
    });
    let packets = releases.each_ref().map(Vec::as_slice);
    let certificate = |count| wire::certificate_payload(
        qualified.round, close, freeze, wire::reconstruct(&qualified, freeze, &packets[..count]).unwrap(),
    );
    let (first, extension) = (certificate(3), certificate(4));
    for legacy in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let slot = |n, bytes: &[u8]| certificate_slot(dir, &qualified, close, freeze, &packets[..n], bytes);
        if legacy {
            retain_once(dir, "certificate.outbox", &first).unwrap();
        } else {
            assert_eq!(slot(3, &first).unwrap(), "certificate-012");
        }
        assert_eq!(slot(4, &extension).unwrap(), "certificate-4");
        assert_eq!(slot(4, &extension).unwrap(), "certificate-4");
        retain_once(dir, "certificate-4.outbox", &extension).unwrap();
        let first_name = if legacy { "certificate" } else { "certificate-012" };
        assert_eq!(slot(3, &first).unwrap(), first_name);
        assert_eq!(std::fs::read(dir.join(format!("{first_name}.intent"))).unwrap(), first);
        assert_eq!(std::fs::read(dir.join("certificate-4.intent")).unwrap(), extension);
        assert!(slot(3, &extension).is_err());
        std::fs::write(dir.join(format!("{first_name}.outbox")), &extension).unwrap();
        assert!(slot(4, &extension).is_err());
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let slot = |records: &[&[u8]], bytes: &[u8]| certificate_slot(dir, &qualified, close, freeze, records, bytes);
    assert_eq!(slot(&packets, &extension).unwrap(), "certificate-4");
    assert_eq!(slot(&packets[..3], &first).unwrap(), "certificate-012");
    let alternate = wire::certificate_payload(qualified.round, close, freeze, wire::reconstruct(&qualified, freeze, &packets[1..]).unwrap());
    assert_eq!(slot(&packets[1..], &alternate).unwrap(), "certificate-123");
    assert_eq!(slot(&packets, &extension).unwrap(), "certificate-4");
}
