//! Read the actual independent release record before consulting the selected
//! state. This projection is local to the reader. It defines no record codec
//! or signing policy and accepts no verifier, layout or fields from the CLI.
use super::*;

// The release supplies the decoder, including its version and canonicality
// checks. Its only input here is the already pinned original byte stream.
// Never pass expected facts to it as a fallback for an incomplete record.
pub(super) type Decoder = fn(&mut dyn Read) -> io::Result<Facts>;

#[cfg_attr(test, derive(Clone, borsh::BorshSerialize, borsh::BorshDeserialize))]
pub(super) struct Facts {
    pub(super) old: Hash64,
    pub(super) corrected: Hash64,
    pub(super) verifier: u16,
    pub(super) profile: Hash64,
    pub(super) anchor: Hash64,
    pub(super) state: Hash64,
    pub(super) certified: Hash64,
    pub(super) liabilities: Hash64,
    pub(super) paid: Hash64,
    pub(super) causes: Vec<String>,
}

impl Approved<'_> {
    pub(super) fn require_decoder(&self) -> io::Result<Decoder> {
        self.decoder.ok_or_else(|| super::super::unavailable("missing reviewed recovery record reader"))
    }

    pub(super) fn check_record(&self, path: &Path, old: ManifestV1, target: ManifestV1) -> io::Result<()> {
        if old.digest()? != self.old.digest
            || target.digest()? != self.corrected.digest
            || target.verifier != self.corrected.verifier
            || target.block != self.anchor
            || target.roots.policy != self.profile
            || target.roots.state != self.state
            || target.roots.authorization_index != self.certified
            || target.roots.liabilities != self.liabilities
            || [self.paid, self.paid_reference, self.profile, self.anchor, self.state, self.certified, self.liabilities]
                .contains(&Hash64::default())
        {
            return Err(invalid("record scope differs from its protected and corrected origins"));
        }
        let decode = self.require_decoder()?;
        let max = usize::try_from(self.record.bytes).map_err(|_| invalid("unrepresentable recovery record"))?;
        let stat = fs::symlink_metadata(path)?;
        if !path.is_absolute() || !stat.is_file() || max == 0 || stat.len() != self.record.bytes {
            return Err(invalid("recovery record type or length differs"));
        }
        let file = fs::File::open(path)?;
        super::super::mounted::same(&file, path)?;
        // Pin the exact complete body, including bytes beyond the evidence
        // header retained by Original::check. Do not decode a second open.
        let mut raw = Vec::new();
        raw.try_reserve_exact(max).map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
        raw.resize(max, 0);
        let mut source = &file;
        source.read_exact(&mut raw)?;
        if source.read(&mut [0])? != 0 || sha256_reader(raw.as_slice())? != self.record.sha256 {
            return Err(invalid("independent record differs from its approved original"));
        }
        let mut stream = raw.as_slice();
        let actual = decode(&mut stream)?;
        if !stream.is_empty()
            || actual.old != self.old.digest
            || actual.corrected != self.corrected.digest
            || actual.verifier != self.corrected.verifier
            || actual.profile != self.profile
            || actual.anchor != self.anchor
            || actual.state != self.state
            || actual.certified != self.certified
            || actual.liabilities != self.liabilities
            || actual.paid != self.paid
            || self.causes.is_empty()
            || actual.causes.len() != self.causes.len()
        {
            return Err(invalid("independent record does not describe this exact recovery"));
        }
        let mut ids = BTreeSet::new();
        for id in &actual.causes {
            if !valid_cause(id) || !ids.insert(id.as_str()) {
                return Err(invalid("unknown or duplicate recovery cause in independent record"));
            }
        }
        if self.causes.iter().any(|c| !ids.remove(c.name)) || !ids.is_empty() {
            return Err(invalid("independent recovery record omits or replaces a stopped cause"));
        }
        if file.metadata()?.len() != self.record.bytes {
            return Err(invalid("independent recovery record changed during verification"));
        }
        super::super::mounted::same(&file, path)
    }
}

#[cfg(test)]
pub(super) fn fixture(mut source: &mut dyn Read) -> io::Result<Facts> {
    use borsh::BorshDeserialize;
    Facts::deserialize_reader(&mut source)
}

#[cfg(test)]
#[test]
fn an_independent_record_must_decode_all_causes_and_commitments_from_the_pinned_bytes() {
    use super::super::tests::local;
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let old = local(dir.path());
    let h = Hash64::from_u64_word;
    let target = ManifestV1 { generation: old.manifest.generation + 1, previous: old.operator, verifier: 2, ..old.manifest };
    let corrected = Release { digest: target.digest().unwrap(), verifier: target.verifier, ..old.release };
    let facts = Facts {
        old: old.operator,
        corrected: corrected.digest,
        verifier: target.verifier,
        profile: target.roots.policy,
        anchor: target.block,
        state: target.roots.state,
        certified: target.roots.authorization_index,
        liabilities: target.roots.liabilities,
        paid: h(117),
        causes: (1..65).map(|i| format!("notice-{}", h(i))).collect(),
    };
    let causes =
        facts.causes.iter().map(|id| Cause { name: id, original: Original { sha256: "fixture", bytes: 1 } }).collect::<Vec<_>>();
    let path = dir.path().join("record");
    let verify = |facts_in: &Facts, trailing: &[u8], decoder: Option<Decoder>| {
        let mut raw = borsh::to_vec(facts_in).unwrap();
        raw.extend_from_slice(trailing);
        assert!(raw.len() > 4097);
        fs::write(&path, &raw).unwrap();
        let digest = sha256_reader(raw.as_slice()).unwrap();
        let record = Approved {
            old: old.release,
            corrected,
            local_handoff: false,
            decoder,
            record: Original { sha256: &digest, bytes: raw.len() as u64 },
            generation_sha256: "fixture",
            original_end_ms: target.expires_ms,
            paid_reference: h(118),
            profile: facts.profile,
            anchor: facts.anchor,
            state: facts.state,
            certified: facts.certified,
            liabilities: facts.liabilities,
            paid: facts.paid,
            causes: &causes,
        };
        record.check_record(&path, old.manifest, target)
    };
    verify(&facts, &[], Some(fixture)).unwrap();
    assert_eq!(verify(&facts, &[], None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(verify(&facts, &[1], Some(fixture)).is_err());
    for other in [
        Facts { paid: h(119), ..facts.clone() },
        Facts { verifier: 3, ..facts.clone() },
        Facts { liabilities: h(120), ..facts.clone() },
        Facts { old: h(121), ..facts.clone() },
    ] {
        assert!(verify(&other, &[], Some(fixture)).is_err());
    }
    let mut replaced = facts.clone();
    *replaced.causes.last_mut().unwrap() = facts.causes[0].clone();
    assert!(verify(&replaced, &[], Some(fixture)).is_err());
    *replaced.causes.last_mut().unwrap() = "lost-custody-v1".into();
    assert!(verify(&replaced, &[], Some(fixture)).is_err());
}
