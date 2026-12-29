//! RFC-0009 §15.7 local, read-only review. No record codec or activation
//! authority is inferred from an operator-supplied document.
use super::{Decision, Guard, Hash64, ManifestV1, Path, PathBuf, Release, companion, fs, invalid, io, read};
use kaspa_consensus_core::config::gc2_input::sha256_reader;
use std::{collections::BTreeSet, io::Read};

/// Same local inventory and SHA256 convention as the launch audit. The
/// independently approved record remains opaque, with no new network wire.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    network: String,
    pub(crate) record: PathBuf,
    sha256: String,
    pub(crate) manifest: PathBuf,
    pub(crate) generation: PathBuf,
    generation_sha256: String,
    paid: Hash64,
    operator_digest: Hash64,
}

struct Original<'a> {
    sha256: &'a str,
    bytes: u64,
}

struct Cause<'a> {
    // The original name contains the authenticated notice ID or local
    // custody cause. Never substitute a newly minted cause for a lost one.
    name: &'a str,
    original: Original<'a>,
}

/// Release-reviewed index of exact originals. It cannot be populated by
/// an inventory file, operator override, RPC, BFT result or peer.
struct Approved<'a> {
    old: Hash64,
    record: Original<'a>,
    corrected: Release,
    generation_sha256: &'a str,
    paid_reference: Hash64,
    profile: Hash64,
    anchor: Hash64,
    state: Hash64,
    certified: Hash64,
    liabilities: Hash64,
    paid: Hash64,
    causes: &'a [Cause<'a>],
}
const APPROVED: &[Approved<'static>] = &[];

impl Original<'_> {
    fn check(&self, path: &Path) -> io::Result<()> {
        let stat = fs::symlink_metadata(path)?;
        if !path.is_absolute() || !stat.is_file() || stat.len() != self.bytes || self.bytes == 0 || self.bytes == u64::MAX {
            return Err(invalid("recovery record type or length differs"));
        }
        let file = fs::File::open(path)?;
        if file.metadata()?.len() != self.bytes || sha256_reader(file.take(self.bytes + 1))? != self.sha256 {
            return Err(invalid("recovery record differs from approved original"));
        }
        Ok(())
    }
}

impl Approved<'_> {
    fn check(&self, guard: &Guard, input: &Request) -> io::Result<()> {
        let target = self.match_originals(guard, input)?;
        super::super::recovery::check_review_candidate(&input.generation, self.generation_sha256, &target, self.paid_reference)?;
        // Do not accept a changed set of causes across the generation read.
        if self.match_originals(guard, input)? != target {
            return Err(invalid("recovery originals changed across inspection"));
        }
        Ok(())
    }

    fn match_originals(&self, guard: &Guard, input: &Request) -> io::Result<ManifestV1> {
        if !guard.is_held()
            || self.old != guard.release.digest
            || input.network != guard.release.network.to_string()
            || input.sha256 != self.record.sha256
            || input.operator_digest != self.corrected.digest
            || input.record.starts_with(&guard.evidence)
            || input.manifest.starts_with(&guard.evidence)
            || input.generation.starts_with(&guard.evidence)
            || self.generation_sha256 != input.generation_sha256
            || input.record == input.manifest
            || input.generation == input.manifest
            || input.record == input.generation
            || self.causes.is_empty()
        {
            return Err(invalid("unapproved or unscoped recovery review"));
        }
        guard.manifest.check_pins(guard.release, guard.operator)?;
        guard.check_directory()?;
        self.record.check(&input.record)?;
        let target = read(&input.manifest)?;
        target.check_pins(self.corrected, input.operator_digest)?;
        if target.transition(Some(&guard.manifest))? != Decision::Update
            || target.block != self.anchor
            || target.roots.policy != self.profile
            || target.roots.state != self.state
            || target.roots.authorization_index != self.certified
            || target.roots.liabilities != self.liabilities
            || self.paid != input.paid
        {
            return Err(invalid("recovery anchor or approved commitments differ"));
        }
        let mut names = BTreeSet::new();
        for item in self.causes {
            let name = item.name;
            if !names.insert(name) || !valid_cause(name) {
                return Err(invalid("unknown or duplicate approved stop cause"));
            }
            let path = guard.evidence.join(name);
            item.original.check(&path)?;
            if let Some(id) = name.strip_prefix("notice-") {
                use borsh::BorshDeserialize;
                let mut f = fs::File::open(&path)?;
                let old = ManifestV1::deserialize_reader(&mut f)?;
                let cause = Hash64::deserialize_reader(&mut f)?;
                if old != guard.manifest || cause.to_string() != id {
                    return Err(invalid("notice ID or protected origin differs"));
                }
            }
        }
        let mut stopped = false;
        for entry in fs::read_dir(&guard.evidence)? {
            let entry = entry?;
            let file = entry.file_name();
            let name = file.to_str().ok_or_else(|| invalid("noncanonical recovery evidence"))?;
            if !entry.file_type()?.is_file() {
                return Err(invalid("unknown recovery evidence type"));
            }
            match name {
                "stopped-v1" if entry.metadata()?.len() == 64 && fs::read(entry.path())? == guard.release.genesis.as_byte_slice() => {
                    stopped = true
                }
                companion::OWNER if read(&entry.path())? == guard.manifest => (),
                _ if names.remove(name) => (),
                _ => return Err(invalid("incomplete recovery cause list or foreign evidence")),
            }
        }
        if !stopped || !names.is_empty() {
            return Err(invalid("missing stop marker or original cause"));
        }
        guard.check_directory()?;
        self.record.check(&input.record)?;
        if read(&input.manifest)? != target {
            return Err(invalid("recovery candidate changed"));
        }
        // paid is a commitment in the approved record; ManifestV1 has no
        // independent paid field. It cannot be treated as replay evidence.
        Ok(target)
    }
}

fn valid_cause(name: &str) -> bool {
    if matches!(name, "lost-custody-v1" | "conflicting-generation") {
        return true;
    }
    let Some(id) = name.strip_prefix("notice-").or_else(|| name.strip_prefix("conflicting-manifest-")) else { return false };
    id.parse::<Hash64>().is_ok_and(|v| v != Hash64::default() && v.to_string() == id)
}

impl Guard {
    pub(super) fn review_originals(&self) -> io::Result<()> {
        let Some(input) = &self.review else { return Ok(()) };
        let mut matches = APPROVED.iter().filter(|row| row.old == self.release.digest && row.record.sha256 == input.sha256);
        let record = matches.next().ok_or_else(|| invalid("no independently approved recovery record"))?;
        if matches.next().is_some() {
            return Err(invalid("ambiguous approved recovery record"));
        }
        let _lock = self.writers.write().map_err(|_| invalid("recovery evidence lock unavailable"))?;
        record.check(self, input)?;
        kaspa_core::warn!(
            "[gc2-bootstrap] recovery originals matched; issuer held pending selected replay and payment reconciliation"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::local;
    use super::*;

    #[test]
    fn original_review_requires_every_retained_cause_and_both_operator_pins_and_never_releases() {
        let d = kaspa_database::utils::get_kaspa_tempdir();
        let external = kaspa_database::utils::get_kaspa_tempdir();
        let q = local(d.path());
        q.seal(true).unwrap();
        let bytes = borsh::to_vec(&q.manifest).unwrap();
        q.stop("lost-custody-v1", &bytes).unwrap();
        let subject = Hash64::from_u64_word(98);
        let name = format!("notice-{subject}");
        let notice = borsh::to_vec(&(
            q.manifest,
            subject,
            Hash64::from_u64_word(22),
            Some((q.manifest.block, 0u32, 1u32)),
            q.manifest.roots.liabilities,
            Hash64::from_u64_word(23),
            b"sealed fixture".as_slice(),
        ))
        .unwrap();
        q.stop(&name, &notice).unwrap();
        let next = ManifestV1 { generation: 2, previous: q.operator, ..q.manifest };
        let pin = next.digest().unwrap();
        let approved = Release { digest: pin, ..q.release };
        let manifest = external.path().join("new");
        let record = external.path().join("record");
        fs::write(&manifest, borsh::to_vec(&next).unwrap()).unwrap();
        let ledger = b"approved fixture";
        fs::write(&record, ledger).unwrap();
        let source_hash = sha256_reader(ledger.as_slice()).unwrap();
        let notice_hash = sha256_reader(notice.as_slice()).unwrap();
        let stop_hash = sha256_reader(bytes.as_slice()).unwrap();
        let causes = [
            Cause { name: &name, original: Original { sha256: &notice_hash, bytes: notice.len() as u64 } },
            Cause { name: "lost-custody-v1", original: Original { sha256: &stop_hash, bytes: bytes.len() as u64 } },
        ];
        let paid = Hash64::from_u64_word(44);
        let approved = Approved {
            old: q.operator,
            record: Original { sha256: &source_hash, bytes: ledger.len() as u64 },
            corrected: approved,
            generation_sha256: "fixture",
            paid_reference: Hash64::from_u64_word(45),
            profile: next.roots.policy,
            anchor: next.block,
            state: next.roots.state,
            certified: next.roots.authorization_index,
            liabilities: next.roots.liabilities,
            paid,
            causes: &causes,
        };
        let mut input = Request {
            network: q.manifest.network.to_string(),
            record,
            sha256: source_hash.clone(),
            manifest,
            operator_digest: pin,
            paid,
            generation: external.path().join("absent"),
            generation_sha256: "fixture".to_owned(),
        };
        assert_eq!(approved.match_originals(&q, &input).unwrap(), next);
        assert!(approved.check(&q, &input).is_err());
        input.paid = Hash64::default();
        assert!(approved.match_originals(&q, &input).is_err());
        input.paid = paid;
        input.operator_digest = q.operator;
        assert!(approved.match_originals(&q, &input).is_err());
        input.operator_digest = pin;
        input.sha256 = stop_hash.clone();
        assert!(approved.match_originals(&q, &input).is_err());
        input.sha256 = source_hash.clone();
        q.stop("conflicting-generation", &bytes).unwrap();
        assert!(approved.match_originals(&q, &input).is_err());
        assert!(q.permit().is_err());
    }
}
