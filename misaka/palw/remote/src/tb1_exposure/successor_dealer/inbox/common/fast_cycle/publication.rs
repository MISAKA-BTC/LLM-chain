//! Actual repeated-cycle VSS publications from the exact encrypted custody.
use super::*;
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_fast_worker_v1::{self as view, CycleSnapshotV1, FastCycleSnapshotV1, RoundSnapshotV1},
    palw_tb1::{fast_cycle_vss as crypto, qualification::Tb1VssEnd},
};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature};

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
            ml_dsa_87::portable::verify(&key.verification_key, message, domain, &sig)
                .map_err(|_| invalid("stored cycle signature is invalid"))?;
            return Ok(packet);
        }
        // The exact durable intent is immutable. A crash before publishing its
        // signature may resume that same deterministic ML-DSA-87 statement.
        // A changed native statement was rejected above and cannot reuse it.
        retain_once(&self.directory, &format!("{name}.intent"), message)?;
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        let sig =
            ml_dsa_87::sign(&key.signing_key, message, domain, [0; 32]).map_err(|_| invalid("cycle ML-DSA-87 signing failed"))?;
        let packet = [message, sig.as_slice()].concat();
        retain_once(&self.directory, &format!("{name}.signed"), &packet)?;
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
        for dealer in 0..4 {
            if phase < 3 {
                let messages = self.with_holder(dealer, storage, |holder, coeff| {
                    holder.fast_cycle_messages(&snapshot.holder_keys, self.round, cuts, phase as u8, &payloads, coeff)
                })?;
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
                let Some((share, local_end)) = self.with_holder(dealer, storage, |holder, _| {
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
fn publication_limits(
    snapshot: &FastCycleSnapshotV1,
    cycle: &CycleSnapshotV1,
    round: &RoundSnapshotV1,
) -> io::Result<Option<(u64, u64, u64, u64, u64)>> {
    let Some(freeze) = round.freeze else { return Ok(None) };
    if let Some(scope) = cycle.review {
        let b = scope.bounds().map_err(invalid)?;
        return Ok(Some((b[6], b[6] + 1, b[7], b[7] + 1, b[8])));
    }
    let start = snapshot.profile.cycle_start(cycle.sequence).map_err(invalid)?;
    let (from, until) = if freeze.purpose == 0 {
        (start, start.checked_add(kaspa_consensus_core::palw_fast_final600::EXEC_RELEASE_END_MS))
    } else {
        (
            start
                .checked_add(kaspa_consensus_core::palw_fast_final600::ORIGINAL_WINDOW_MS[1])
                .ok_or_else(|| invalid("PANEL release clock overflow"))?,
            start.checked_add(kaspa_consensus_core::palw_fast_final600::PANEL_READY_END_MS),
        )
    };
    let until = until.ok_or_else(|| invalid("cycle publication clock overflow"))?;
    Ok(Some((until, from, until, from, until)))
}
impl DealerCustody<'_> {
    fn native_publication(
        &self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
    ) -> io::Result<()> {
        view::current(native, snapshot.tip, snapshot.import_epoch)?;
        let mut called = false;
        native.palw_tb1_read_schedule_state(snapshot.tip, snapshot.tip, &mut |state| {
            if called {
                return Err(invalid("publication repeated native state callback"));
            }
            called = true;
            let (actual, purpose) =
                state.fast_vss_round(self.round)?.ok_or_else(|| invalid("publication has no actual native round"))?;
            if cycle.accepted.as_ref() != Some(&actual)
                || actual.round_refs(state)?[purpose as usize] != round.round
                || state.fast_vss_freeze(self.round)? != round.freeze
                || state.fast_vss_short_freeze(self.round)? != round.short_freeze
                || state.fast_vss_releases(self.round)? != round.releases
                || state.fast_vss_review_scope(actual.id())? != cycle.review
                || kaspa_consensus_core::palw_state_v2::fast_vss::role_keys(state, actual.plan.lease)? != snapshot.holder_keys
                || round.round.id() != self.round
                || actual.reclaimed_at.is_some()
            {
                return Err(invalid("publication differs from exact native freeze, scope, or custody"));
            }
            Ok(())
        })?;
        if !called {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        view::current(native, snapshot.tip, snapshot.import_epoch)
    }

    /// The caller exchanges this one original vote with its consented peers.
    /// A fixed name and Original-scoped custody slot forbid a second freeze
    /// after a branch change. Missing signed bytes resume only the same intent.
    pub fn short_vote(
        &self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        authorize: &mut dyn FnMut(&str, &[u8]) -> io::Result<()>,
    ) -> io::Result<Option<Vec<u8>>> {
        use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
        let Some((through, _, _, _, _)) = publication_limits(snapshot, cycle, round)? else { return Ok(None) };
        if snapshot.clock.0 > through || round.short_freeze.is_some() || round.certificate.is_some() {
            return Ok(None);
        }
        self.native_publication(native, snapshot, cycle, round)?;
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
        &self,
        native: &dyn ConsensusApi,
        snapshot: &FastCycleSnapshotV1,
        cycle: &CycleSnapshotV1,
        round: &RoundSnapshotV1,
        key: &MLDSA87KeyPair,
        storage: &[u8; 32],
        authorize: &mut dyn FnMut(&str, &[u8]) -> io::Result<()>,
    ) -> io::Result<Vec<(String, Vec<u8>)>> {
        use kaspa_consensus_core::palw_tb1::fast_cycle_release as wire;
        let Some((_, from, release_through, certificate_from, through)) = publication_limits(snapshot, cycle, round)? else {
            return Ok(Vec::new());
        };
        if round.certificate.is_some() || round.short_freeze.is_none() || snapshot.clock.0 < from || snapshot.clock.0 > through {
            return Ok(Vec::new());
        }
        self.native_publication(native, snapshot, cycle, round)?;
        let freeze = round.freeze.ok_or_else(|| invalid("publication lost native freeze"))?;
        let ready = cycle.accepted.as_ref().and_then(|r| r.ready()).ok_or_else(|| invalid("publication lost original Ready"))?;
        let qualified = ready.rounds[freeze.purpose as usize];
        let mut journal = self.resume_release_journal(storage)?;
        journal.observe_branch(native)?;
        let mut packets = Vec::new();
        if snapshot.clock.0 <= release_through
            && !round.releases.iter().any(|r| wire::decode_release(&r.payload).is_ok_and(|r| usize::from(r.holder) == self.seat))
        {
            let mut shares = Vec::new();
            for dealer in (0..4).filter(|d| qualified.dealer_mask & (1 << d) != 0) {
                let end = round
                    .ends
                    .as_ref()
                    .and_then(|e| e[dealer])
                    .ok_or_else(|| invalid("release lost accepted qualified dealer end"))?;
                let share = self.with_ready_share(dealer, end.end, storage, Ok)?;
                shares.push((dealer, share));
            }
            let message = wire::release_message(&qualified, freeze.freeze, self.seat as u8, &shares)?;
            let packet = self.signature_once(native, snapshot, "share-release", &message, wire::RELEASE_DOMAIN, key, authorize)?;
            wire::verify_release(&snapshot.holder_keys, &qualified, freeze.freeze, &packet)?;
            packets.push(("share-release".into(), packet));
        }
        if snapshot.clock.0 >= certificate_from && round.releases.len() >= 3 {
            let records: Vec<_> = round.releases.iter().map(|r| r.payload.as_slice()).collect();
            let recovered = wire::reconstruct(&qualified, freeze.freeze, &records)?;
            let packet = wire::certificate_payload(self.round, freeze.close.block, freeze.freeze, recovered);
            authorize("certificate", &packet)?;
            retain_once(&self.directory, "certificate.outbox", &packet)?;
            packets.push(("certificate".into(), packet));
        }
        self.native_publication(native, snapshot, cycle, round)?;
        Ok(packets)
    }
}
