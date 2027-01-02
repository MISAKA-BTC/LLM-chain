//! One ordered signing decision for a Ready or a complete VSS correction set.
//! The original reservation and packet names and bytes are also the legacy format.
use super::*;
use crate::tb1_exposure::minimal_review_vote::{lock, optional_file};
use kaspa_consensus_core::palw_tb1::{ready_carrier::COMMON_READY_CONTEXT, vss_public::COMMON_PUBLIC_CONTEXT};
#[cfg(test)]
use libcrux_ml_dsa::ml_dsa_87;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;

const WIDTH: usize = 4627;

pub(super) struct Group<'a> {
    name: String,
    files: Vec<String>,
    reservation: Vec<u8>,
    messages: &'a [Vec<u8>],
    domain: &'static [u8],
}

pub(super) struct Snapshot {
    name: String,
    records: Vec<(String, Option<Vec<u8>>)>,
}

impl Snapshot {
    pub(super) fn recheck(&self, dir: &Path) -> io::Result<()> {
        let _guard = lock(dir, &self.name)?;
        for (file, expected) in &self.records {
            if &optional_file(&dir.join(file), expected.as_ref().map_or(WIDTH, Vec::len))? != expected {
                return Err(invalid("selected VSS signing records changed"));
            }
        }
        Ok(())
    }
}

impl<'a> Group<'a> {
    pub(super) fn ready(id: &str, message: &'a Vec<u8>) -> Self {
        Self {
            name: format!("ready-{id}"),
            files: vec![format!("ready-packet-{id}")],
            reservation: message.clone(),
            messages: std::slice::from_ref(message),
            domain: COMMON_READY_CONTEXT,
        }
    }

    pub(super) fn correction(name: String, messages: &'a [Vec<u8>]) -> io::Result<Self> {
        if messages.len() > 3 {
            return Err(invalid("too many common VSS corrections"));
        }
        let digests: Vec<_> = messages.iter().map(|m| *blake2b_simd::blake2b(m).as_array()).collect();
        Ok(Self {
            // Inspect every possible prior packet even if this branch has fewer complaints.
            files: (0..3).map(|i| format!("{name}-{i}.packet")).collect(),
            name,
            reservation: borsh::to_vec(&digests)?,
            messages,
            domain: COMMON_PUBLIC_CONTEXT,
        })
    }

    pub(super) fn publish(
        &self,
        dir: &Path,
        key: &MLDSA87KeyPair,
        current: impl Fn() -> io::Result<()>,
        custody: impl FnOnce(bool) -> io::Result<()>,
    ) -> io::Result<()> {
        self.publish_with(dir, &key.verification_key, current, custody, |message| {
            kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&key.signing_key, message, self.domain, [0; 32]).map_err(|_| invalid("common VSS signing failed"))
        })
    }

    fn publish_with(
        &self,
        dir: &Path,
        key: &MLDSA87VerificationKey,
        current: impl Fn() -> io::Result<()>,
        custody: impl FnOnce(bool) -> io::Result<()>,
        mut sign: impl FnMut(&[u8]) -> io::Result<MLDSA87Signature>,
    ) -> io::Result<()> {
        let _guard = lock(dir, &self.name)?;
        let reserved = format!("reserved-{}", self.name);
        let preparing = format!("preparing-{}", self.name);
        let attempted = format!("attempted-{}", self.name);
        let staged = format!("unpublished-{}", self.name);
        let read = |name: &str, max| optional_file(&dir.join(name), max);
        let recorded = read(&reserved, self.reservation.len())?;
        let unsigned = read(&preparing, self.reservation.len())?;
        let started = read(&attempted, self.reservation.len())?;
        if started.is_some() && (unsigned.is_some() || recorded.is_none()) {
            return Err(invalid("SigningStateUncertain: common VSS signing history differs from reservation"));
        }
        if recorded.iter().chain(&unsigned).chain(&started).any(|bytes| bytes != &self.reservation) {
            return Err(invalid("conflicting common VSS reservation"));
        }
        let count = self.messages.len();
        let mut signatures = read(&staged, count * WIDTH)?;
        let resume_publication = signatures.is_some();
        if signatures.as_ref().is_some_and(|bytes| bytes.len() != count * WIDTH) {
            return Err(invalid("incomplete common VSS signature set"));
        }
        let mut saved = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            let message = self.messages.get(i);
            let packet = read(file, message.map_or(0, Vec::len) + WIDTH)?;
            if let Some(packet) = packet {
                let bytes = message
                    .and_then(|m| packet.strip_prefix(m.as_slice()))
                    .filter(|s| s.len() == WIDTH)
                    .ok_or_else(|| invalid("different retained common VSS packet"))?;
                if let Some(all) = &signatures
                    && &all[i * WIDTH..(i + 1) * WIDTH] != bytes
                {
                    return Err(invalid("different staged and published VSS signatures"));
                }
                saved.extend_from_slice(bytes);
            }
        }
        if !saved.is_empty() && signatures.is_none() {
            if saved.len() != count * WIDTH {
                return Err(invalid("SigningStateUncertain: incomplete common VSS packet set"));
            }
            signatures = Some(saved);
        }
        if let Some(bytes) = &signatures {
            if recorded.is_none() || unsigned.is_some() || count == 0 {
                return Err(invalid("SigningStateUncertain: common VSS signature without reservation"));
            }
            self.verify(bytes, key)?;
        } else if recorded.is_some() && unsigned.is_none() {
            return Err(invalid("SigningStateUncertain: common VSS reservation without original signatures"));
        }
        if count == 0 {
            return Ok(());
        }

        current()?;
        if signatures.is_none() {
            // A stale view during share persistence can safely resume before signing.
            // A durable attempt survives loss of both the public packet and its reservation.
            retain_once(dir, &preparing, &self.reservation)?;
            retain_once(dir, &reserved, &self.reservation)?;
        }
        custody(signatures.is_some())?;
        let bytes = match signatures {
            Some(_) if !resume_publication => return current(),
            Some(bytes) => bytes,
            None => {
                current()?;
                std::fs::rename(dir.join(&preparing), dir.join(&attempted))?;
                File::open(dir)?.sync_all()?;
                if let Err(error) = current() {
                    // No signing call yet, so the preparation can still be resumed.
                    std::fs::rename(dir.join(&attempted), dir.join(&preparing))?;
                    File::open(dir)?.sync_all()?;
                    return Err(error);
                }
                let mut bytes = Vec::with_capacity(count * WIDTH);
                for message in self.messages {
                    bytes.extend_from_slice(sign(message)?.as_slice());
                }
                self.verify(&bytes, key)?;
                // Keep the signed originals private across a moving tip or partial publication.
                retain_once(dir, &staged, &bytes)?;
                bytes
            }
        };
        current()?;
        for ((file, message), signature) in self.files.iter().zip(self.messages).zip(bytes.chunks_exact(WIDTH)) {
            retain_once(dir, file, &[message.as_slice(), signature].concat())?;
        }
        match std::fs::remove_file(dir.join(staged)) {
            Ok(()) => File::open(dir)?.sync_all()?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        current()
    }

    pub(super) fn snapshot(&self, packets: &[(String, Vec<u8>)]) -> Snapshot {
        let mut records = vec![(format!("reserved-{}", self.name), Some(self.reservation.clone()))];
        for file in &self.files {
            records.push((file.clone(), packets.iter().find(|(name, _)| name == file).map(|(_, raw)| raw.clone())));
        }
        Snapshot { name: self.name.clone(), records }
    }

    /// Reopen the entire signed set before offering any member for funding.
    pub(super) fn published(&self, dir: &Path, key: &MLDSA87VerificationKey) -> io::Result<Vec<(String, Vec<u8>)>> {
        let _guard = lock(dir, &self.name)?;
        let recorded = optional_file(&dir.join(format!("reserved-{}", self.name)), self.reservation.len())?;
        if recorded.as_deref() != Some(self.reservation.as_slice()) {
            return Err(invalid("selected VSS reservation missing or changed"));
        }
        let mut packets = Vec::new();
        let mut signatures = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            let message = self.messages.get(i);
            let raw = optional_file(&dir.join(file), message.map_or(0, Vec::len) + WIDTH)?;
            match (message, raw) {
                (Some(body), Some(bytes)) if bytes.len() == body.len() + WIDTH && bytes.starts_with(body) => {
                    signatures.extend_from_slice(&bytes[body.len()..]);
                    packets.push((file.clone(), bytes));
                }
                (None, None) => (),
                _ => return Err(invalid("incomplete selected VSS publication")),
            }
        }
        self.verify(&signatures, key)?;
        Ok(packets)
    }

    fn verify(&self, signatures: &[u8], key: &MLDSA87VerificationKey) -> io::Result<()> {
        for (message, bytes) in self.messages.iter().zip(signatures.chunks_exact(WIDTH)) {
            let signature = MLDSA87Signature::new(bytes.try_into().map_err(|_| invalid("incorrect common VSS signature width"))?);
            kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify(key, message, self.domain, &signature).map_err(|_| invalid("invalid retained common VSS signature"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, fs};

    fn reuse(group: &Group<'_>, dir: &Path, key: &MLDSA87VerificationKey) -> io::Result<()> {
        group.publish_with(
            dir,
            key,
            || Ok(()),
            |signed| {
                assert!(signed);
                Ok(())
            },
            |_| panic!("must not sign twice"),
        )
    }

    #[test]
    fn ready_reuses_the_original_and_rejects_lost_records_before_signing() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let key = ml_dsa_87::generate_key_pair([31; 32]);
        let other = ml_dsa_87::generate_key_pair([32; 32]);
        let message = vec![1, 2, 3];
        let group = Group::ready("a-0-1", &message);
        let packet = dir.join("ready-packet-a-0-1");
        let reserved = dir.join("reserved-ready-a-0-1");
        group
            .publish(
                dir,
                &key,
                || Ok(()),
                |signed| {
                    assert!(!signed);
                    Ok(())
                },
            )
            .unwrap();
        let original = fs::read(&packet).unwrap();
        assert_eq!(group.published(dir, &key.verification_key).unwrap(), vec![("ready-packet-a-0-1".to_owned(), original.clone())]);
        assert!(group.published(dir, &other.verification_key).is_err());
        assert_eq!(fs::read(&reserved).unwrap(), message);
        reuse(&group, dir, &key.verification_key).unwrap();
        assert_eq!(fs::read(&packet).unwrap(), original);
        assert!(reuse(&group, dir, &other.verification_key).is_err());
        let fork = vec![3, 2, 1];
        assert!(reuse(&Group::ready("a-0-1", &fork), dir, &key.verification_key).is_err());
        fs::remove_file(&reserved).unwrap();
        assert!(group.published(dir, &key.verification_key).is_err());
        assert!(reuse(&group, dir, &key.verification_key).is_err());
        assert!(reuse(&Group::ready("a-0-1", &fork), dir, &key.verification_key).is_err());
        assert!(!reserved.exists());
        fs::write(&reserved, &message).unwrap();
        let mut bad = original;
        bad[message.len()] ^= 1;
        fs::write(&packet, bad).unwrap();
        assert!(reuse(&group, dir, &key.verification_key).is_err());
        fs::remove_file(packet).unwrap();
        assert!(reuse(&group, dir, &key.verification_key).is_err());
        fs::remove_file(&reserved).unwrap();
        assert!(reuse(&group, dir, &key.verification_key).is_err());
        assert!(!reserved.exists());
    }

    #[test]
    fn corrections_check_the_full_ordered_set_before_any_signature() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let key = ml_dsa_87::generate_key_pair([33; 32]);
        let messages = [vec![1], vec![2], vec![3]];
        let group = Group::correction("vss-test".into(), &messages).unwrap();
        group.publish(dir, &key, || Ok(()), |_| Ok(())).unwrap();
        // Existing deployments have only the reservation and signed packets.
        fs::remove_file(dir.join("attempted-vss-test")).unwrap();
        let packets = group.published(dir, &key.verification_key).unwrap();
        assert_eq!(packets.len(), messages.len());
        let snapshot = group.snapshot(&packets);
        snapshot.recheck(dir).unwrap();
        reuse(&group, dir, &key.verification_key).unwrap();
        let reordered = [vec![2], vec![1], vec![3]];
        let changed = Group::correction("vss-test".into(), &reordered).unwrap();
        assert!(reuse(&changed, dir, &key.verification_key).is_err());
        fs::remove_file(dir.join("vss-test-0.packet")).unwrap();
        assert!(snapshot.recheck(dir).is_err());
        assert!(group.published(dir, &key.verification_key).is_err());
        assert!(reuse(&group, dir, &key.verification_key).is_err());
        fs::remove_file(dir.join("reserved-vss-test")).unwrap();
        // Only old higher indexes exist. Even a shorter new batch cannot sign.
        let shorter = Group::correction("vss-test".into(), &messages[..1]).unwrap();
        assert!(reuse(&shorter, dir, &key.verification_key).is_err());
        assert!(!dir.join("reserved-vss-test").exists());
        assert!(!dir.join("vss-test-0.packet").exists());
    }

    #[test]
    fn stale_view_preserves_signed_originals_and_resumes_partial_publication() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let key = ml_dsa_87::generate_key_pair([34; 32]);
        let messages = [vec![5], vec![6]];
        let group = Group::correction("vss-scope".into(), &messages).unwrap();
        let signed = Cell::new(0);
        let current = || if signed.get() > 0 { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) };
        let outcome = group.publish_with(
            dir,
            &key.verification_key,
            current,
            |_| Ok(()),
            |message| {
                signed.set(signed.get() + 1);
                ml_dsa_87::sign(&key.signing_key, message, COMMON_PUBLIC_CONTEXT, [0; 32]).map_err(|_| invalid("test signing failed"))
            },
        );
        assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(signed.get(), 2);
        let staged = dir.join("unpublished-vss-scope");
        let bytes = fs::read(&staged).unwrap();
        assert!(!dir.join("vss-scope-0.packet").exists());
        retain_once(dir, "vss-scope-0.packet", &[messages[0].as_slice(), &bytes[..WIDTH]].concat()).unwrap();
        reuse(&group, dir, &key.verification_key).unwrap();
        assert_eq!(fs::read(dir.join("vss-scope-1.packet")).unwrap(), [messages[1].as_slice(), &bytes[WIDTH..]].concat());
        assert!(!staged.exists());
    }

    #[test]
    fn failed_share_retention_can_resume_but_missing_signed_share_cannot_be_recreated() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let key = ml_dsa_87::generate_key_pair([35; 32]);
        let round = Hash64::from_bytes([1; 64]);
        let end = Tb1VssEnd { end_anchor: [1; 64], transcript_root: [2; 64] };
        let value = Tb1Field::from_bytes(&[0; 66]).unwrap();
        let message = ready_body(round, 1, 2, end).unwrap();
        let group = Group::ready(&format!("{round}-1-2"), &message);
        let first = group.publish_with(
            dir,
            &key.verification_key,
            || Ok(()),
            |_| Err(io::ErrorKind::WouldBlock.into()),
            |_| panic!("custody did not finish"),
        );
        assert!(first.is_err());
        let custody = |signed: bool| check_ready_share(dir, round, 1, 2, end, value, &[7; 32], !signed);
        group.publish(dir, &key, || Ok(()), custody).unwrap();
        let label = [b"ready".as_slice(), &end.end_anchor, &end.transcript_root].concat();
        let share = entry(dir, round, &label, 1, 2, 2);
        fs::remove_file(&share.path).unwrap();
        assert!(group.publish_with(dir, &key.verification_key, || Ok(()), custody, |_| panic!("missing share")).is_err());
        assert!(!share.path.exists());
    }
}
