//! The three signatures form one irreversible attempt. A frozen debit is
//! recoverable before that attempt. After it starts only the original packet
//! may resume, including when one signer or the final filesystem sync failed.
use super::*;
use std::{fs::File, io::Write};

fn uncertain() -> io::Error {
    bad("SigningStateUncertain: missing or inconsistent resident Job signing evidence")
}

struct Record<'a> {
    root: &'a Path,
    template: Hash64,
    ordinal: u64,
}

impl Record<'_> {
    fn name(&self, suffix: &str) -> String {
        trial_name(self.template, self.ordinal, suffix)
    }
    fn read(&self, suffix: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        bounded_packet(&self.root.join(self.name(suffix)), limit)
    }
    fn fingerprint(&self, frozen: &[u8]) -> io::Result<Hash64> {
        Ok(digest(&borsh::to_vec(&(b"resident-job-signing-v1", self.template, self.ordinal, digest(frozen)))?))
    }
    fn checksum(&self, frozen: &[u8], packet: &[u8]) -> io::Result<Hash64> {
        Ok(digest(&borsh::to_vec(&(b"resident-job-original-v1", self.fingerprint(frozen)?, digest(packet)))?))
    }
    fn pending(&self, frozen: &[u8]) -> io::Result<bool> {
        Ok(self.read("unsigned-v1", 64)?.as_deref() == Some(self.fingerprint(frozen)?.as_byte_slice())
            && self.read("signing-v1", 64)?.is_none()
            && self.read("seal-v1", 64)?.is_none()
            && self.read("signed", offer::MAX_PAYLOAD_BYTES)?.is_none())
    }
    fn save(&self, suffix: &str, bytes: &[u8]) -> io::Result<()> {
        retain_once(self.root, &self.name(suffix), bytes)
    }
    #[cfg(test)]
    fn begin(&self, frozen: &[u8]) -> io::Result<()> {
        self.begin_checked(frozen, || Ok(()))
    }
    fn begin_checked(&self, frozen: &[u8], check: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        if !self.pending(frozen)? || self.read("intent", offer::MAX_BODY_BYTES + 128)?.as_deref() != Some(frozen) {
            return Err(uncertain());
        }
        // Idempotent retention alone would let two callers acquire the same
        // signing turn. Only the first no-clobber writer can pass this gate.
        let mut temp = tempfile::NamedTempFile::new_in(self.root)?;
        temp.write_all(self.fingerprint(frozen)?.as_byte_slice())?;
        temp.as_file().sync_all()?;
        // Recheck the selected lease and resources immediately before the
        // irreversible transition. A stale quote leaves the unsigned row.
        check()?;
        temp.persist_noclobber(self.root.join(self.name("signing-v1")))
            .map_err(|e| if e.error.kind() == io::ErrorKind::AlreadyExists { uncertain() } else { e.error })?;
        File::open(self.root)?.sync_all()?;
        // A surviving start marker or the disappearance of the unsigned
        // marker independently forbids a second attempt.
        std::fs::remove_file(self.root.join(self.name("unsigned-v1")))?;
        File::open(self.root)?.sync_all()
    }
    fn finish(&self, frozen: &[u8], packet: &[u8]) -> io::Result<()> {
        self.save("seal-v1", self.checksum(frozen, packet)?.as_byte_slice())?;
        self.save("signed", packet)?;
        self.verify(frozen, packet)
    }
    fn verify(&self, frozen: &[u8], packet: &[u8]) -> io::Result<()> {
        let started = self.read("signing-v1", 64)?;
        let seal = self.read("seal-v1", 64)?;
        if self.read("unsigned-v1", 64)?.is_some() {
            return Err(uncertain());
        }
        // Complete legacy originals still undergo the native signature
        // and frozen-offer checks in open/sign_retained/ready. A legacy
        // intent alone cannot demonstrate that a signature never began.
        if started.is_none() && seal.is_none() {
            return Ok(());
        }
        if started.as_deref() != Some(self.fingerprint(frozen)?.as_byte_slice())
            || seal.as_deref() != Some(self.checksum(frozen, packet)?.as_byte_slice())
        {
            return Err(uncertain());
        }
        Ok(())
    }
}

/// Called for a fresh trial before the action debit under the holder lease.
/// A stale unsigned quote can be replaced only while there is no action,
/// intent or signing attempt. A marker alone never authorizes a signature.
pub(super) fn prepare(root: &Path, template: Hash64, ordinal: u64, frozen: &[u8]) -> io::Result<()> {
    let row = Record { root, template, ordinal };
    if row.read("intent", offer::MAX_BODY_BYTES + 128)?.is_some()
        || row.read("signing-v1", 64)?.is_some()
        || row.read("seal-v1", 64)?.is_some()
        || row.read("signed", offer::MAX_PAYLOAD_BYTES)?.is_some()
    {
        return Err(uncertain());
    }
    let fingerprint = row.fingerprint(frozen)?;
    if let Some(old) = row.read("unsigned-v1", 64)? {
        if old == fingerprint.as_byte_slice() {
            return Ok(());
        }
        // No prior debit. The caller has independently checked that the
        // same ordinal is absent in both the trial and authority journals.
        std::fs::remove_file(root.join(row.name("unsigned-v1")))?;
        File::open(root)?.sync_all()?;
    }
    row.save("unsigned-v1", fingerprint.as_byte_slice())
}

/// Keep the full debit in the restored trial map even if the signed
/// projection is unreadable. Never hide a missing or malformed intent,
/// since that would hide the reservation from the aggregate budgets.
pub(super) fn restore(root: &Path, template: Hash64, ordinal: u64) -> io::Result<Option<(Vec<u8>, Option<Vec<u8>>)>> {
    let row = Record { root, template, ordinal };
    let Some(frozen) = row.read("intent", offer::MAX_BODY_BYTES + 128)? else {
        if row.read("signed", offer::MAX_PAYLOAD_BYTES)?.is_some() {
            return Err(uncertain());
        }
        return Ok(None);
    };
    let packet = match row.read("signed", offer::MAX_PAYLOAD_BYTES).and_then(|packet| {
        if let Some(raw) = &packet {
            row.verify(&frozen, raw)?;
        }
        Ok(packet)
    }) {
        Ok(packet) => packet,
        Err(error) => {
            kaspa_core::warn!("[palw-tb1-holder] retained Job original held template={template} ordinal={ordinal}: {error}");
            None
        }
    };
    Ok(Some((frozen, packet)))
}

pub(super) fn can_resume(root: &Path, template: Hash64, ordinal: u64) -> io::Result<bool> {
    let row = Record { root, template, ordinal };
    let frozen = row.read("intent", offer::MAX_BODY_BYTES + 128)?.ok_or_else(uncertain)?;
    if let Some(packet) = row.read("signed", offer::MAX_PAYLOAD_BYTES)? {
        row.verify(&frozen, &packet)?;
        return Ok(true);
    }
    let resumable = row.pending(&frozen)?;
    if !resumable {
        kaspa_core::debug!(
            "[palw-tb1-holder] SigningStateUncertain template={template} ordinal={ordinal} retain debit pending exact signed Job"
        );
    }
    Ok(resumable)
}

// Original inputs are unique in a verified template. Search only the
// claimed cycle and verify the complete frozen trial before using its slot.
fn original_ordinal(
    inputs: &[TransactionOutpoint],
    first: u64,
    end: u64,
    slots: u64,
    sequence: u64,
    point: TransactionOutpoint,
) -> io::Result<u64> {
    let start = ordinal(first, end, slots, sequence, 0)?;
    let after = start.checked_add(slots).ok_or_else(uncertain)?;
    let range = usize::try_from(start).map_err(bad)?..usize::try_from(after).map_err(bad)?;
    let index = inputs.get(range).ok_or_else(uncertain)?.iter().position(|p| *p == point).ok_or_else(uncertain)?;
    start.checked_add(index as u64).ok_or_else(uncertain)
}

impl JobSource {
    pub(in crate::palw_tb1_holder::successor_exchange::fast_cycle) fn check_job_send(
        &self,
        root: &Path,
        authority: &authority::Authority,
        params: &Params,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        candidate_daa: u64,
        payload: &[u8],
    ) -> io::Result<()> {
        // Identify the local grant first. This does not replace the
        // selected bond owner and native verification in read_signed/ready.
        let reward: [u8; 2592] = self.keys[1].verification_key.as_slice().try_into().map_err(bad)?;
        let body = offer::decode_and_verify(payload, &self.profile, |_| Some(reward))?;
        let ordinal = original_ordinal(
            &self.terms.original_fee_inputs,
            self.terms.first_sequence,
            self.terms.end_sequence_exclusive,
            self.terms.jobs_per_cycle,
            body.cycle_sequence,
            body.original_fee.input,
        )?;
        let trial = self.trials.get(&ordinal).ok_or_else(uncertain)?;
        if self.pending.contains(&ordinal) || trial.offer != body || self.terms.worker_policy != authority.id() {
            return Err(uncertain());
        }
        if candidate_daa.max(native.get_virtual_daa_score()) >= body.job.deadline_exclusive_daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.check_trial(trial)?;
        authority.check_job_reservation(self.id, ordinal, body.cycle_sequence, &body.message()?)?;
        let original = self.read_signed(root, native, params, tip, epoch, ordinal)?.ok_or(io::ErrorKind::WouldBlock)?;
        if original.payload.as_slice() != payload {
            return Err(uncertain());
        }
        resources::recheck(root, params, native, tip, epoch, authority.id(), trial)
    }

    pub(super) fn sign_retained(
        &self,
        root: &Path,
        authority: &authority::Authority,
        trial: &Trial,
        before_sign: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.check_trial(trial)?;
        let message = trial.offer.message()?;
        authority.check_job_reservation(self.id, trial.ordinal, trial.offer.cycle_sequence, &message)?;
        let (intent, packet) = trial_records(root, self.id, trial.ordinal)?.ok_or_else(uncertain)?;
        let saved: Trial = borsh::from_slice(&intent)?;
        check_frozen_trial(&saved, trial)?;
        let row = Record { root, template: self.id, ordinal: trial.ordinal };
        if let Some(packet) = packet {
            row.verify(&intent, &packet)?;
            let reward: [u8; 2592] = self.keys[1].verification_key.as_slice().try_into().map_err(bad)?;
            if offer::decode_and_verify(&packet, &self.profile, |_| Some(reward))? != trial.offer {
                return Err(bad("SigningStateUncertain: saved Job packet changes its exact intent"));
            }
            return Ok(());
        }
        let domains = trial.offer.signature_domains()?;
        // An existing packet is always readable above. For a new minimal
        // packet keep the writer's volume occupied through durable sealing.
        let _outbox = trial.offer.review.is_some().then(|| resources::outbox::signing(root, message.len())).transpose()?;
        row.begin_checked(&intent, before_sign)?;
        let signatures =
            signatures_for_reserved(authority, self.id, trial.ordinal, trial.offer.cycle_sequence, &message, domains, &self.keys)?;
        let payload = trial.offer.payload([signatures[0].as_ref(), signatures[1].as_ref(), signatures[2].as_ref()])?;
        row.finish(&intent, &payload)
    }

    pub(super) fn read_signed(
        &self,
        root: &Path,
        native: &dyn ConsensusApi,
        params: &Params,
        tip: Hash64,
        epoch: u64,
        ordinal: u64,
    ) -> io::Result<Option<JobPacket>> {
        let trial = self.trials.get(&ordinal).ok_or_else(uncertain)?;
        let (intent, payload) = trial_records(root, self.id, ordinal)?.ok_or_else(uncertain)?;
        check_frozen_trial(&borsh::from_slice(&intent)?, trial)?;
        let payload = payload.ok_or_else(uncertain)?;
        Record { root, template: self.id, ordinal }.verify(&intent, &payload)?;
        let packet =
            JobPacket { action: trial_action(self.id, ordinal)?, template: self.id, ordinal, offer: trial.offer.clone(), payload };
        let ready = selected_offer_ready(native, params, tip, epoch, &packet.offer, OfferProof::Signed(&packet, Some(self)))?;
        Ok(ready.is_some().then_some(packet))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn row(root: &Path, ordinal: u64) -> Record<'_> {
        Record { root, template: Hash64::from_u64_word(600), ordinal }
    }

    #[test]
    fn reconnect_can_only_resolve_the_original_input_in_its_frozen_cycle() {
        let inputs: Vec<_> = (0..6).map(|i| TransactionOutpoint::new(Hash64::from_u64_word(70), i)).collect();
        for (i, &point) in inputs.iter().enumerate() {
            let expected = 100 + i as u64 / 2;
            assert_eq!(original_ordinal(&inputs, 100, 103, 2, expected, point).unwrap(), i as u64);
            for other in [99, 100, 101, 102, 103] {
                if other != expected {
                    assert!(original_ordinal(&inputs, 100, 103, 2, other, point).is_err());
                }
            }
        }
        assert!(original_ordinal(&inputs[..5], 100, 103, 2, 102, inputs[4]).is_err());
        assert!(original_ordinal(&inputs, 0, u64::MAX, 2, u64::MAX - 2, inputs[0]).is_err());
    }

    #[test]
    fn no_second_attempt_after_any_interrupted_signature_or_missing_original() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let frozen = b"frozen";
        for ordinal in 0..6 {
            let r = row(root, ordinal);
            prepare(root, r.template, ordinal, frozen).unwrap();
            r.save("intent", frozen).unwrap();
            assert!(can_resume(root, r.template, ordinal).unwrap());
            r.begin(frozen).unwrap();
            match ordinal {
                0 => (), // interrupted after fsync and before a signature
                1 => r.save("seal-v1", r.checksum(frozen, b"original").unwrap().as_byte_slice()).unwrap(),
                2 | 3 => {
                    r.finish(frozen, b"original").unwrap();
                    if ordinal == 2 {
                        fs::remove_file(root.join(r.name("signed"))).unwrap();
                    } else {
                        fs::write(root.join(r.name("signed")), b"different witness").unwrap();
                    }
                }
                4 => fs::remove_file(root.join(r.name("signing-v1"))).unwrap(),
                _ => fs::write(root.join(r.name("signing-v1")), b"short").unwrap(),
            }
            let (saved, packet) = restore(root, r.template, ordinal).unwrap().unwrap();
            assert_eq!(saved, frozen);
            assert!(packet.is_none());
            assert!(!matches!(can_resume(root, r.template, ordinal), Ok(true)));
            assert!(r.begin(frozen).is_err());
            assert!(prepare(root, r.template, ordinal, b"replacement").is_err());
        }
        // A separate ordinal can still complete on the same holder.
        let r = row(root, 7);
        prepare(root, r.template, r.ordinal, frozen).unwrap();
        r.save("intent", frozen).unwrap();
        r.begin(frozen).unwrap();
        r.finish(frozen, b"independent").unwrap();
        assert!(r.begin(frozen).is_err());
        assert_eq!(restore(root, r.template, 7).unwrap().unwrap().1.unwrap(), b"independent");
    }

    #[test]
    fn unsigned_reprice_and_legacy_original_are_distinct_from_unknown_legacy_intent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let r = row(root, 9);
        prepare(root, r.template, 9, b"stale").unwrap();
        prepare(root, r.template, 9, b"fresh").unwrap();
        r.save("intent", b"fresh").unwrap();
        assert!(r.begin(b"stale").is_err());
        let stale = r.begin_checked(b"fresh", || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(can_resume(root, r.template, 9).unwrap());
        r.begin(b"fresh").unwrap();
        r.finish(b"fresh", b"exact").unwrap();
        assert!(r.verify(b"changed", b"exact").is_err());
        assert!(r.verify(b"fresh", b"changed").is_err());
        let legacy = row(root, 10);
        legacy.save("intent", b"old").unwrap();
        assert!(!can_resume(root, legacy.template, 10).unwrap());
        assert!(legacy.begin(b"old").is_err());
        legacy.save("signed", b"legacy-packet").unwrap();
        assert_eq!(restore(root, legacy.template, 10).unwrap().unwrap().1.unwrap(), b"legacy-packet");
    }

    #[test]
    fn exclusive_start_survives_failure_before_removing_unsigned_hint() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let r = row(root, 1);
        let frozen = b"same";
        prepare(root, r.template, 1, frozen).unwrap();
        r.save("intent", frozen).unwrap();
        r.save("signing-v1", r.fingerprint(frozen).unwrap().as_byte_slice()).unwrap();
        assert!(!can_resume(root, r.template, 1).unwrap());
        assert!(r.begin(frozen).is_err());
        assert!(root.join(r.name("unsigned-v1")).exists());
        assert!(!root.join(r.name("signed")).exists());
    }

    #[test]
    fn identical_signing_turn_has_only_one_winner() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let r = row(root, 1);
        prepare(root, r.template, 1, b"frozen").unwrap();
        r.save("intent", b"frozen").unwrap();
        std::thread::scope(|scope| {
            let other = scope.spawn(|| r.begin(b"frozen"));
            let here = r.begin(b"frozen");
            assert_ne!(here.is_ok(), other.join().unwrap().is_ok());
        });
        assert!(!can_resume(root, r.template, 1).unwrap());
    }

    #[test]
    fn signed_storage_failure_keeps_the_trial_and_its_budget_visible() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let r = row(root, 1);
        prepare(root, r.template, 1, b"frozen").unwrap();
        r.save("intent", b"frozen").unwrap();
        r.begin(b"frozen").unwrap();
        fs::create_dir(root.join(r.name("signed"))).unwrap();
        assert!(r.finish(b"frozen", b"original").is_err());
        assert!(can_resume(root, r.template, 1).is_err());
        assert_eq!(restore(root, r.template, 1).unwrap().unwrap(), (b"frozen".to_vec(), None));
        fs::remove_dir(root.join(r.name("signed"))).unwrap();
        assert!(!can_resume(root, r.template, 1).unwrap());
        assert!(r.begin(b"frozen").is_err());
    }
}
