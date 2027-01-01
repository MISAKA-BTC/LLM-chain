//! One optional journal continuation on the existing snapshot session.
//! It shares the original spill, byte limits, peer charge and expiry.
//! This independent stream identity does not replace the native heads.
use super::*;

#[derive(Default)]
pub(super) struct JournalSuffix {
    requested: bool,
    pending: Option<(Hash64, u64)>,
    pub(super) offset: u64,
}

impl SnapshotSender {
    pub(crate) fn append_journals_v2(&mut self, emit: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
        if self.profile.is_none() || self.next != 0 || self.journals.requested || self.expired() {
            return Err(invalid("unexpected snapshot journal attachment"));
        }
        self.journals.requested = true;
        self.spill.file.seek(SeekFrom::Start(self.total))?;
        let mut output = SpillOutput { file: &mut self.spill.file, storage: &mut self.spill.storage, written: self.total };
        let mut writer = BoundedHashWriter { file: &mut output, hash: stream_hasher(self.point), total: self.total };
        let mut live = LeaseDeadlineWriter { inner: &mut writer, created: self.spill.created, checked_bytes: 0 };
        emit(&mut live)?;
        live.flush()?;
        let n = writer.total - self.total;
        if n != 0 {
            self.journals.pending = Some((writer.hash.finalize(), n));
        }
        Ok(())
    }

    pub(crate) fn extra_bytes_v2(&self) -> usize {
        self.journals.pending.map_or(0, |(_, n)| n as usize) + self.charges.as_ref().map_or(0, |p| p.bytes().len())
    }

    pub(crate) fn serving_journals_v2(&self) -> bool {
        self.journals.offset != 0
    }

    pub(crate) fn requested_journals_v2(&self) -> bool {
        self.journals.requested
    }

    pub(super) fn advertised_journals_v2(&self) -> Vec<u8> {
        if self.next != self.count {
            return Vec::new();
        }
        self.journals.pending.map_or_else(Vec::new, |(root, _)| root.as_byte_slice().to_vec())
    }

    pub(crate) fn advance_journals_v2(&mut self) -> bool {
        if self.next != self.count {
            return false;
        }
        let Some((root, bytes)) = self.journals.pending.take() else { return false };
        self.journals.offset = self.total;
        self.profile = None;
        self.root = root;
        self.total = bytes;
        self.count = chunk_count(bytes);
        self.next = 0;
        true
    }
}

pub(crate) struct VerifiedJournals {
    spill: SnapshotSpill,
    bytes: u64,
}

impl VerifiedJournals {
    pub(crate) fn reader(&mut self) -> kaspa_consensus_core::api::PruningJournalsV2<'_> {
        (&mut self.spill.file as &mut dyn Read).take(self.bytes)
    }
}

impl SnapshotReceiver {
    pub(crate) fn finish_journals_v2(mut self) -> Result<VerifiedJournals, NativeSnapshotDecodeErrorV1> {
        if self.profile.is_some() || self.spill.expired() {
            return Err(invalid("unexpected snapshot journal profile or expiry").into());
        }
        self.verify_local_spill_v1()?;
        self.spill.file.seek(SeekFrom::Start(0)).map_err(NativeSnapshotDecodeErrorV1::LocalStorage)?;
        Ok(VerifiedJournals { spill: self.spill, bytes: self.total })
    }
}

#[cfg(test)]
#[test]
fn pruning_journal_continuation_reuses_spill_and_rechecks_every_chunk_before_import() {
    let budget = Arc::new(Semaphore::new(2));
    let spill = || SnapshotSpill::with_budget(budget.clone()).unwrap();
    let point = Hash64::from_u64_word(23);
    let profile = SnapshotCompressionV1 { codec: SNAPSHOT_CODEC_ZLIB_V1, nonce: [7; 32], decoded: 8 };
    let mut sender = SnapshotSender::encode_profile(spill(), point, &23u64, Some(profile)).unwrap();
    let mut raw = vec![41u8; CHUNK_BYTES + 11];
    raw[CHUNK_BYTES..].fill(73);
    sender.append_journals_v2(|out| out.write_all(&raw)).unwrap();
    assert_eq!(sender.extra_bytes_v2(), raw.len());
    assert!(!sender.advance_journals_v2());
    assert!(sender.advertised_journals_v2().is_empty());
    assert!(sender.append_journals_v2(|_| Ok(())).is_err());
    let (primary, _lease) = sender.reply_message(point, None, 0).unwrap();
    assert!(sender.advance_journals_v2());
    let root = sender.root;
    assert_eq!(primary.journal_root.as_slice(), root.as_byte_slice());
    assert_eq!(sender.count, 2);
    let mut receiver = SnapshotReceiver::new(spill(), point, root, sender.total, sender.count).unwrap();
    for i in 0..sender.count {
        let (reply, _ticket) = sender.reply_message(point, (i != 0).then_some(root), i).unwrap();
        assert!(reply.journal_root.is_empty() && reply.relay_charges.is_empty());
        let digest = Hash64::from_bytes(reply.chunk_hash.as_slice().try_into().unwrap());
        receiver.accept(point, root, reply.total_bytes, reply.chunk_count, i, digest, &reply.palw_state).unwrap();
        assert_eq!(receiver.complete(), i == 1);
    }
    assert!(!sender.advance_journals_v2());
    assert!(sender.reply_message(point, None, 0).is_err());
    let mut archive = receiver.finish_journals_v2().unwrap();
    let mut bytes = Vec::new();
    let mut reader = archive.reader();
    reader.read_to_end(&mut bytes).unwrap();
    assert_eq!(reader.limit(), 0);
    assert_eq!(bytes, raw);
    drop(archive);
    drop(sender);
    assert_eq!(budget.available_permits(), 2);
}
