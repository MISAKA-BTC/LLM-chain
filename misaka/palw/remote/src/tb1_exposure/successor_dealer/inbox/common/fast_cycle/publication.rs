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
        if prior.is_some() {
            return Err(invalid("SigningStateUncertain: interrupted cycle signature requires recovery"));
        }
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
