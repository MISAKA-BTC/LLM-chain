//! One private recovery image per payer. The shared book sees only digests.
//! The original journal writer lease covers staging, append and acknowledgement.
use super::{Debits, File, Group, Hash64, Path, PathBuf, io};
use crate::palw_tb1_holder::successor_exchange::{funding::bounded_packet, retain_once};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_input_reservations::shared::Membership;

const LIMIT: usize = (64 << 10) * 64 + (20 << 10);
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "SigningStateUncertain: incomplete resident reservation or changed payment authority")
}
fn sum(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::State::new().update(b"MISAKA/payer-recovery/v1").update(bytes).finalize().as_array())
}
pub(super) fn name(policy: Hash64) -> String {
    format!("resident-prepared-v1-{policy}")
}

#[derive(BorshSerialize, BorshDeserialize, PartialEq, Eq, Debug)]
pub(in crate::palw_tb1_holder) enum Attachments {
    Ordinary { child: Option<Vec<u8>>, income: Vec<(u32, Vec<u8>)> },
    Minimal,
}

#[derive(BorshSerialize, BorshDeserialize)]
pub(in crate::palw_tb1_holder) struct Image {
    version: u16,
    genesis: Hash64,
    policy: Hash64,
    member: Hash64,
    pub index: u64,
    pub bytes: Vec<u8>,
    pub attachments: Attachments,
}
impl Image {
    fn encode(&self) -> io::Result<Vec<u8>> {
        let body = borsh::to_vec(self)?;
        if body.len() > LIMIT - 64 {
            return Err(bad());
        }
        Ok([sum(&body).as_byte_slice().as_slice(), body.as_slice()].concat())
    }
    fn decode(raw: &[u8], genesis: Hash64, policy: Hash64, member: Hash64) -> io::Result<Self> {
        let (pin, body) = raw.split_first_chunk::<64>().ok_or_else(bad)?;
        if raw.len() > LIMIT || pin != &sum(body).as_bytes() {
            return Err(bad());
        }
        let image: Self = borsh::from_slice(body)?;
        if (image.version, image.genesis, image.policy, image.member) != (1, genesis, policy, member)
            || image.bytes.is_empty()
            || image.bytes.len() > 16 << 10
            || image.encode()?.as_slice() != raw
        {
            return Err(bad());
        }
        Ok(image)
    }
    // Re-derive keys from the original journal codec. Never create a
    // payment or a new authority from recovery material.
    pub(in crate::palw_tb1_holder) fn resume(
        root: &Path,
        genesis: Hash64,
        policy: Hash64,
        decode: impl FnOnce(&Self) -> io::Result<Group>,
        install: impl FnOnce(&Self) -> io::Result<()>,
    ) -> io::Result<Option<Append>> {
        Self::resume_at(&super::reservation_home(root)?, root, genesis, policy, decode, install)
    }
    pub(super) fn resume_at(
        home: &Path,
        root: &Path,
        genesis: Hash64,
        policy: Hash64,
        decode: impl FnOnce(&Self) -> io::Result<Group>,
        install: impl FnOnce(&Self) -> io::Result<()>,
    ) -> io::Result<Option<Append>> {
        let path = root.join(name(policy));
        let Some(raw) = bounded_packet(&path, LIMIT)? else { return Ok(None) };
        let Some(member) = Membership::open(home)? else {
            let guard = misaka_input_reservations::shared::resident_guard(home, root)?;
            if root.join(format!("resident-shared-inputs-v1-{policy}")).try_exists()? {
                return Err(bad());
            }
            let image = Self::decode(&raw, genesis, policy, Hash64::default())?;
            let group = decode(&image)?;
            if group.index as u64 != image.index || group.record.as_byte_slice() != blake2b_simd::blake2b(&image.bytes).as_bytes() {
                return Err(bad());
            }
            let receipt = Append { _standalone: Some(guard), image: Some((path, raw)) };
            let mut ledger = misaka_input_reservations::jobs::Ledger::open(home, genesis)?;
            ledger.pin_inputs_with(group.record, &group.job_inputs(), || receipt.check())?;
            drop(ledger);
            install(&image)?;
            return Ok(Some(receipt));
        };
        member.check_resident_target(root, genesis, policy)?;
        let pin = root.join(format!("resident-shared-inputs-v1-{policy}"));
        if bounded_packet(&pin, 64)?.as_deref() != Some(member.id().as_byte_slice()) {
            return Err(bad());
        }
        let image = Self::decode(&raw, genesis, policy, member.id())?;
        let group = decode(&image)?;
        if group.index as u64 != image.index || group.record.as_byte_slice() != blake2b_simd::blake2b(&image.bytes).as_bytes() {
            return Err(bad());
        }
        let mut grant = group.hold(genesis, policy)?.grant;
        super::source::split(&member, root, genesis, policy, &group, &mut grant)?;
        let receipt = Append::shared(path, raw);
        if !member.commit_resident_for(&grant, true, genesis, policy, &group.inputs, || receipt.check())? {
            // Another fully indexed group won before the shared rename.
            // A local row or seal would contradict that proof.
            for prefix in
                ["autonomous-reservation", "autonomous-commit-v1", "minimal-payment-reservation", "minimal-payment-commit-v1"]
            {
                if bounded_packet(&root.join(format!("{prefix}-{policy}-{}", image.index)), 16 << 10)?.is_some() {
                    return Err(bad());
                }
            }
            receipt.finish()?;
            return Ok(None);
        }
        receipt.check()?;
        install(&image)?;
        member.hold(&grant, true)?;
        // The caller checks the full journal and shared prefix before ack.
        Ok(Some(receipt))
    }
}

#[must_use]
pub(in crate::palw_tb1_holder) struct Append {
    // The standalone append must finish before enrollment can scan the journal.
    _standalone: Option<File>,
    image: Option<(PathBuf, Vec<u8>)>,
}
impl Append {
    fn shared(path: PathBuf, raw: Vec<u8>) -> Self {
        Self { _standalone: None, image: Some((path, raw)) }
    }
    pub(super) fn prepare(scope: &Debits, group: &Group, bytes: &[u8], attachments: Attachments) -> io::Result<Self> {
        let (policy, member, guard) = match (&scope.shared, &scope.standalone_home) {
            (Some(book), None) => (book.policy, book.member.id(), None),
            (None, Some(home)) => (
                scope.standalone_policy.ok_or_else(bad)?,
                Hash64::default(),
                Some(misaka_input_reservations::shared::resident_guard(home, &scope.root.path)?),
            ),
            _ => return Err(bad()),
        };
        if bytes.len() > 16 << 10 || group.record.as_byte_slice() != blake2b_simd::blake2b(bytes).as_bytes() {
            return Err(bad());
        }
        let image = Image {
            version: 1,
            genesis: scope.genesis,
            policy,
            member,
            index: group.index as u64,
            bytes: bytes.to_vec(),
            attachments,
        };
        let path = scope.root.path.join(name(policy));
        if bounded_packet(&path, LIMIT)?.is_some() {
            return Err(bad());
        }
        Ok(Self { _standalone: guard, image: Some((path, image.encode()?)) })
    }
    pub(super) fn stage(&self) -> io::Result<()> {
        let (path, raw) = self.image.as_ref().ok_or_else(bad)?;
        retain_once(path.parent().ok_or_else(bad)?, path.file_name().and_then(|s| s.to_str()).ok_or_else(bad)?, raw)?;
        self.check()
    }
    fn check(&self) -> io::Result<()> {
        let (path, raw) = self.image.as_ref().ok_or_else(bad)?;
        if bounded_packet(path, LIMIT)?.as_ref() != Some(raw) {
            return Err(bad());
        }
        Ok(())
    }
    pub(in crate::palw_tb1_holder) fn finish(self) -> io::Result<()> {
        if let Some((path, _)) = &self.image {
            self.check()?;
            let dir = File::open(path.parent().ok_or_else(bad)?)?;
            dir.sync_all()?;
            std::fs::remove_file(path)?;
            dir.sync_all()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image() -> Image {
        let h = Hash64::from_u64_word;
        Image {
            version: 1,
            genesis: h(1),
            policy: h(2),
            member: h(3),
            index: 5,
            bytes: vec![6; 256],
            attachments: Attachments::Ordinary { child: Some(vec![9; 320]), income: vec![(2, vec![7; 250]), (3, vec![8; 66])] },
        }
    }
    #[test]
    fn resume_rejects_torn_reordered_or_foreign_payer_images() {
        let h = Hash64::from_u64_word;
        let original = image();
        let mut raw = original.encode().unwrap();
        let decoded = Image::decode(&raw, h(1), h(2), h(3)).unwrap();
        assert_eq!(decoded.index, 5);
        assert_eq!(decoded.bytes, original.bytes);
        assert_eq!(decoded.attachments, original.attachments);
        for (a, b, c) in [(4, 2, 3), (1, 4, 3), (1, 2, 4)] {
            assert!(Image::decode(&raw, h(a), h(b), h(c)).is_err());
        }
        for n in [0, 63, 64, 150, raw.len() - 1] {
            assert!(Image::decode(&raw[..n], h(1), h(2), h(3)).is_err());
        }
        let end = raw.len() - 1;
        raw.swap(end, end - 100);
        assert!(Image::decode(&raw, h(1), h(2), h(3)).is_err());
    }
    #[test]
    fn private_stage_survives_interruption_and_only_exact_image_can_be_acknowledged() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(name(image().policy));
        let pending = || Append::shared(path.clone(), image().encode().unwrap());
        pending().stage()?;
        pending().stage()?;
        assert!(Append::shared(path.clone(), vec![1]).finish().is_err());
        assert!(path.exists());
        pending().finish()?;
        assert!(!path.exists());
        Ok(())
    }
}
