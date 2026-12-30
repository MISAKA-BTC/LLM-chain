//! Optional read-only mount of a different host's retained evidence.
//! The pinned local path is not an authority. Only submit a complete
//! G2FAULT3 source to the normal selected-history validator. In particular,
//! a stopped marker, a local conflict, or a peer's bookkeeping cannot stop
//! this node and none of those bytes are sent to peers.
use super::*;
use borsh::BorshDeserialize;
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_gc2::court_v3::{
        notice::{Incoming, Location, Notice, PREFIX},
        registration,
    },
    palw_native_resource_v1::reserve_native_pending_requests_v1,
};

mod original;

#[derive(Debug)]
pub(super) struct Inbox {
    root: PathBuf,
    directory: std::sync::OnceLock<File>,
    cursor: Mutex<Option<fs::ReadDir>>,
}

pub(super) fn same(file: &File, path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (held, here) = (file.metadata()?, fs::symlink_metadata(path)?);
        if (held.dev(), held.ino()) == (here.dev(), here.ino()) && !here.is_symlink() {
            return Ok(());
        }
    }
    Err(unavailable("notice archive identity unavailable or changed"))
}

pub(super) enum Inspection<'a> {
    Retained,
    Pinned(&'a str),
    CompletePinnedSave(&'a str, u64),
}

fn fault_intent(label: &str) -> Option<&str> {
    label.strip_prefix(super::persistence::INTENT)?.strip_prefix(super::persistence::FAULT)
}

impl Inbox {
    pub(super) fn local(root: PathBuf) -> Self {
        Self { root, directory: std::sync::OnceLock::new(), cursor: Mutex::new(None) }
    }

    pub(super) fn open(path: &Path, local: &Path) -> io::Result<Self> {
        if !path.is_absolute()
            || path.components().any(|part| matches!(part, std::path::Component::ParentDir))
            || path.starts_with(local)
            || local.starts_with(path)
        {
            return Err(invalid("separate canonical notice archive required"));
        }
        Ok(Self::local(path.to_owned()))
    }

    // Do not make retained evidence from another host a prerequisite
    // for reading the local stopped owner. Pin on the first available pass.
    fn check_mount(&self) -> io::Result<()> {
        if self.root.canonicalize()? != self.root || !fs::symlink_metadata(&self.root)?.is_dir() {
            return Err(invalid("noncanonical notice archive"));
        }
        if self.directory.get().is_none() {
            let _ = self.directory.set(File::open(&self.root)?);
        }
        same(self.directory.get().ok_or_else(|| unavailable("missing notice mount"))?, &self.root)
    }

    /// At most one candidate and a small bounded scan per invocation. A
    /// failed read advances the cursor; retry on the following directory pass.
    fn next(&self) -> io::Result<Option<(Hash64, PathBuf)>> {
        self.scan(false)
    }

    fn scan(&self, local: bool) -> io::Result<Option<(Hash64, PathBuf)>> {
        self.check_mount()?;
        let mut cursor = self.cursor.lock().map_err(|_| unavailable("notice archive reader unavailable"))?;
        if cursor.is_none() {
            *cursor = Some(fs::read_dir(&self.root)?);
        }
        for _ in 0..16 {
            let Some(next) = cursor.as_mut().and_then(Iterator::next) else {
                *cursor = None;
                break;
            };
            let entry = next?;
            let name = entry.file_name();
            let Some(label) = name.to_str() else { continue };
            let fault = if local { fault_intent(label) } else { None };
            let label = if local {
                // The intent may be the only surviving name if the process
                // stopped before it opened the staging file.
                label
                    .strip_prefix(super::persistence::DATA)
                    .or_else(|| label.strip_prefix(super::persistence::INTENT))
                    .unwrap_or(label)
            } else {
                label
            };
            let Some(suffix) = fault.or_else(|| label.strip_prefix("notice-")) else { continue };
            let Ok(id) = suffix.parse::<Hash64>() else { continue };
            if id != Hash64::default() && id.to_string() == suffix && entry.file_type()?.is_file() {
                return Ok(Some((id, entry.path())));
            }
        }
        Ok(None)
    }

    fn receive(
        &self,
        guard: &Guard,
        params: &Params,
        native: &dyn ConsensusApi,
        forward: impl FnOnce(Hash64, Vec<u8>),
    ) -> io::Result<()> {
        let profile = params.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
        let tip = native.get_checked_sink_v1().map_err(|_| unavailable("missing selected notice point"))?;
        let header = native.get_header(tip).map_err(|_| unavailable("missing selected notice header"))?;
        let Some(contract) = registration::release(profile, header.daa_score)? else { return Ok(()) };
        if header.hash != tip || contract.activation.checkpoint != guard.release.digest {
            return Err(invalid("notice archive outside selected checkpoint"));
        }
        let Some((id, path)) = self.next()? else { return Ok(()) };
        let maximum = contract.bounds.maximum(contract.activation.max_notice_bytes)?;
        let frame = profile.manifest().certification.max_certificate_bytes;
        self.with_envelope(guard, id, &path, maximum, frame, |data, position, _, _| {
            let notice = Notice::read(&data, contract.activation, contract.bounds)?;
            if notice.location() != position {
                return Err(invalid("notice differs from retained position"));
            }
            let original = notice.original();
            // Hand the complete checked original to the transport. It keeps
            // the old single-frame limit for every unnegotiated connection.
            relay_source(data, 0, original, |id, bytes| native.gc2_submit_notice_v3(id, bytes), forward)
        })
    }

    fn with_envelope<T>(
        &self,
        guard: &Guard,
        id: Hash64,
        path: &Path,
        cap: u32,
        frame: u32,
        consume: impl FnOnce(Vec<u8>, Option<Location>, Hash64, Hash64) -> io::Result<T>,
    ) -> io::Result<T> {
        let limit = borsh::object_length(&guard.manifest)? as u64 + 4 * 64 + 73 + 4 + u64::from(cap);
        let file = File::open(&path)?;
        same(&file, &path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > limit || meta.len() == 0 {
            return Err(invalid("oversized or empty notice envelope"));
        }
        let mut input = (&file).take(meta.len());
        let (size, position, branch, paid) = prefix(&mut input, guard.manifest, id, cap)?;
        if input.limit() != u64::from(size) {
            return Err(invalid("foreign or incomplete retained notice"));
        }
        let scratch = if size > frame { frame } else { 0 };
        let _bytes = reserve_native_pending_requests_v1(meta.len() + u64::from(scratch))
            .map_err(|_| unavailable("notice capacity unavailable"))?;
        let data = assemble(&mut input, id, size, frame)?;
        if input.limit() != 0 || file.metadata()?.len() != meta.len() {
            return Err(unavailable("notice envelope changed"));
        }
        same(&file, &path)?;
        self.check_mount()?;
        consume(data, position, branch, paid)
    }

    /// Retained notices use the original local branch, never a peer's
    /// claimed tip or a new admission against the current parent.
    pub(super) fn review(
        &self,
        guard: &Guard,
        params: &Params,
        reader: review::Reader<'_>,
        id: Hash64,
        inspection: Inspection<'_>,
        after_original: impl FnOnce(Hash64, &[u8]) -> io::Result<()>,
    ) -> io::Result<Hash64> {
        if !guard.is_held() || self.root != guard.evidence {
            return Err(invalid("not a held local notice archive"));
        }
        guard.check_directory()?;
        self.check_mount()?;
        let name = format!("notice-{id}");
        let native = reader.api();
        // File completion and inspection of the corrected points must
        // happen once, outside the native history continuation.
        let replay = |branch, position, paid, data: &[u8]| {
            reader.notice_route(guard.manifest.block, branch, |api| api.gc2_review_notice_v3(id, branch, position, paid, data))?;
            after_original(branch, data)
        };
        // Pinned review is read-only. Before that review the factory may
        // finish a save only when the actual staged envelope matches both
        // the independent approval and the already durable local intent.
        let (path, resume, approved, approved_bytes) = match inspection {
            Inspection::Pinned(pin) => (self.root.join(&name), false, Some(pin), None),
            Inspection::Retained => {
                let (path, resume) = guard.incident_path(&name)?;
                (path, resume, None, None)
            }
            Inspection::CompletePinnedSave(pin, bytes) => {
                let (path, resume) = guard.incident_path(&name)?;
                if !resume {
                    return Err(invalid("notice save changed before recovery inspection"));
                }
                (path, true, Some(pin), Some(bytes))
            }
        };
        if resume
            && path == self.root.join(format!("{}{name}", super::persistence::DATA))
            && let Some(source) = original::Interrupted::before_header(&path, guard.manifest, id)?
        {
            // A mount is never an authority on the local observation.
            // Before reading its claimed branch from the selected history,
            // require a byte-exact opening of the original local intent.
            let mut approval = approved.zip(approved_bytes);
            let (maximum, frame) = source.read_limits(
                guard,
                id,
                || {
                    if let Some(pin) = approval {
                        return Ok(pin);
                    }
                    // The stopped online reader has no factory pin. Carry
                    // its independently opened pin into the full read too.
                    let pin = guard.retained_notice_pin(params, id)?;
                    approval = Some(pin);
                    Ok(pin)
                },
                |branch| original::limits(guard, params, native, branch),
                || {
                    let profile = params.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
                    let (activation, bounds) = registration::notice_frame_contract(profile).ok_or(io::ErrorKind::Unsupported)?;
                    if activation.checkpoint != guard.release.digest {
                        return Err(invalid("mounted original has another active checkpoint"));
                    }
                    Ok((bounds.maximum(activation.max_notice_bytes)?, profile.manifest().certification.max_certificate_bytes))
                },
            )?;
            return source.reacquire(
                guard,
                id,
                (maximum, frame),
                approval,
                |local| reader.notice_reference(guard.manifest.block, local),
                |branch, position, paid, data| {
                    if original::limits(guard, params, native, branch)? != (maximum, frame) {
                        return Err(invalid("historical notice bounds changed during reacquisition"));
                    }
                    replay(branch, position, paid, data)
                },
            );
        }
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(invalid("invalid retained notice entry"));
        }
        let mut file = File::open(&path)?;
        same(&file, &path)?;
        let prior = ManifestV1::deserialize_reader(&mut file)?;
        let cause = Hash64::deserialize_reader(&mut file)?;
        let branch = Hash64::deserialize_reader(&mut file)?;
        if prior != guard.manifest || id != cause || branch == Hash64::default() {
            return Err(invalid("retained notice origin differs"));
        }
        let (cap, frame) = original::limits(guard, params, native, branch)?;
        if resume {
            // Only the original local header supplies the branch, position
            // and payment reference. Never copy those from another host.
            use std::io::Seek;
            file.rewind()?;
            let (size, position, at, paid) = prefix(&mut file, guard.manifest, id, cap)?;
            let expected = file.stream_position()?.checked_add(u64::from(size)).ok_or_else(|| invalid("notice size overflow"))?;
            if branch != at || approved_bytes.is_some_and(|bytes| bytes != expected) {
                return Err(invalid("interrupted notice differs from its original observation"));
            }
            if file.metadata()?.len() < expected {
                if path != self.root.join(format!("{}{name}", super::persistence::DATA))
                    || approved.is_none() && !guard.published.load(Ordering::Acquire)
                {
                    return Err(invalid("only a checked stopped reader may complete a staged notice"));
                }
                let inbox = guard.inbox.as_ref().ok_or_else(|| unavailable("missing independent notice source"))?;
                inbox.check_mount()?;
                let source = inbox.root.join(&name);
                if !fs::symlink_metadata(&source)?.is_file() {
                    return Err(invalid("invalid mounted notice original"));
                }
                inbox.with_envelope(guard, id, &source, size, frame, |data, location, _, _| {
                    if data.len() != size as usize || location != position {
                        return Err(invalid("mounted notice has another size or position"));
                    }
                    if let Some(pin) = approved {
                        verify_review_original(pin, guard.manifest, id, branch, position, paid, &data)?;
                    }
                    let header = borsh::to_vec(&(guard.manifest, id, branch, position, guard.manifest.roots.liabilities, paid, size))?;
                    guard.restore_notice_suffix(id, Some(&file), &header, &data, || {
                        replay(branch, position, paid, &data)?;
                        inbox.check_mount()
                    })
                })?;
                same(&file, &self.root.join(&name))?;
                guard.check_directory()?;
                return Ok(branch);
            }
        }
        self.with_envelope(guard, id, &path, cap, frame, |data, position, at, paid| {
            if at != branch {
                return Err(invalid("retained notice branch changed"));
            }
            if let Some(pin) = approved {
                verify_review_original(pin, guard.manifest, id, branch, position, paid, &data)?;
            }
            replay(branch, position, paid, &data)?;
            if resume {
                let len = u32::try_from(data.len()).map_err(|_| invalid("oversized interrupted notice"))?;
                let header = borsh::to_vec(&(guard.manifest, id, branch, position, guard.manifest.roots.liabilities, paid, len))?;
                same(&file, &path)?;
                guard.resume_incident(&name, &file, &[&header, &data])?;
            }
            Ok(())
        })?;
        same(&file, &self.root.join(&name))?;
        guard.check_directory()?;
        Ok(branch)
    }
}

// The digest covers the original stop_notice envelope, including the
// observation and paid reference. Hash the actual bytes passed to replay,
// even when the path and its prior contents were checked independently.
fn verify_review_original(
    expected: &str,
    pin: ManifestV1,
    id: Hash64,
    branch: Hash64,
    position: Option<Location>,
    paid: Hash64,
    data: &[u8],
) -> io::Result<()> {
    let len = u32::try_from(data.len()).map_err(|_| invalid("retained notice too large"))?;
    let header = borsh::to_vec(&(pin, id, branch, position, pin.roots.liabilities, paid, len))?;
    if kaspa_consensus_core::config::gc2_input::sha256_reader(header.as_slice().chain(data))? != expected {
        return Err(invalid("selected replay differs from approved notice original"));
    }
    Ok(())
}

fn relay_source(
    mut data: Vec<u8>,
    offset: usize,
    original: Hash64,
    check: impl FnOnce(Hash64, &[u8]) -> io::Result<bool>,
    forward: impl FnOnce(Hash64, Vec<u8>),
) -> io::Result<()> {
    if check(original, data.get(offset..).ok_or_else(|| invalid("missing original notice"))?)? {
        data.drain(..offset);
        forward(original, data);
    }
    Ok(())
}

// No allocation based on a nested length until both the original codec
// maximum and the total file length are known. These fields are fixed size.
pub(super) fn prefix(
    input: &mut impl Read,
    expected: ManifestV1,
    id: Hash64,
    cap: u32,
) -> io::Result<(u32, Option<Location>, Hash64, Hash64)> {
    let pin = ManifestV1::deserialize_reader(input)?;
    let cause = Hash64::deserialize_reader(input)?;
    let branch = Hash64::deserialize_reader(input)?;
    let position = Option::<Location>::deserialize_reader(input)?;
    let obligations = Hash64::deserialize_reader(input)?;
    let paid = Hash64::deserialize_reader(input)?;
    let size = u32::deserialize_reader(input)?;
    if pin != expected
        || id != cause
        || branch == Hash64::default()
        || obligations != expected.roots.liabilities
        || paid == Hash64::default()
        || size > cap
        || size < PREFIX.len() as u32
    {
        return Err(invalid("foreign or incomplete retained notice"));
    }
    Ok((size, position, branch, paid))
}

// One invocation owns one local input under the shared history permit.
// A short read drops the entire pending assembly. No partial bytes survive
// to be combined with another original, even on the next directory pass.
fn assemble(input: &mut impl Read, id: Hash64, size: u32, frame: u32) -> io::Result<Vec<u8>> {
    if frame == 0 || size < PREFIX.len() as u32 {
        return Err(invalid("invalid notice frame size"));
    }
    let width = frame.min(size) as usize;
    let mut scratch = Vec::new();
    scratch.try_reserve_exact(width).map_err(|_| unavailable("notice frame unavailable"))?;
    scratch.resize(width, 0);
    let source = if size <= frame {
        input.read_exact(&mut scratch)?;
        scratch
    } else {
        let mut incoming = Incoming::new(size, 1, u64::from(size))?;
        let mut offset = 0;
        loop {
            let n = frame.min(size - offset);
            let part = &mut scratch[..n as usize];
            input.read_exact(part)?;
            if let Some(data) = incoming.append(id, size, offset, part)? {
                break data;
            }
            offset += n;
            if offset >= size {
                return Err(invalid("incomplete segmented notice"));
            }
        }
    };
    if source.len() != size as usize || !source.starts_with(PREFIX) {
        return Err(invalid("invalid complete notice source"));
    }
    Ok(source)
}

#[cfg(test)]
fn envelope(data: &[u8], expected: ManifestV1, id: Hash64, cap: u32) -> io::Result<(usize, Option<Location>, Hash64, Hash64)> {
    let mut tail = data;
    let (size, position, branch, paid) = prefix(&mut tail, expected, id, cap)?;
    if tail.len() != size as usize || !tail.starts_with(PREFIX) {
        return Err(invalid("incomplete notice source"));
    }
    Ok((data.len() - tail.len(), position, branch, paid))
}

impl Guard {
    fn needs_selected_read(&self) -> bool {
        self.inbox.is_some() || self.is_held()
    }
}

impl Watch {
    pub fn recovery_requested(self) -> bool {
        self.0.review.is_some() && self.0.is_held()
    }

    /// A previous pass, even if complete, cannot describe an owner which
    /// is now unavailable or has been replaced.
    pub fn awaiting_selected_reader(self) {
        if self.recovery_requested() {
            self.0.awaiting_review_reader();
        }
    }

    pub fn needs_selected_read(self) -> bool {
        self.0.needs_selected_read()
    }

    /// Called only while the shared public history read permit is held.
    pub fn observe_selected(
        self,
        params: &Params,
        native: &dyn ConsensusApi,
        forward: impl FnOnce(Hash64, Vec<u8>),
    ) -> io::Result<()> {
        let g = self.0;
        if !g.published.load(Ordering::Acquire)
            || !guard(params)?.is_some_and(|bound| std::ptr::eq(bound, g))
            || native.is_consensus_in_transitional_ibd_state()
        {
            return Err(unavailable("notice inspection awaiting the verified owner"));
        }
        let inbox = match &g.inbox {
            Some(inbox) => inbox.receive(g, params, native, forward),
            None => Ok(()),
        };
        // An unavailable or malformed remote item never supplies recovery
        // authority and never suppresses inspection of a pinned local record.
        let reviewed = g.review_selected(params, native);
        let review = if g.is_held() && (g.review.is_none() || reviewed.is_err()) {
            // Keep rechecking saved causes, one bounded file at a time,
            // after restart and after each import. This never clears a hold.
            match g.retained.scan(true)? {
                Some((block, path)) if path.file_name().and_then(|name| name.to_str()).and_then(fault_intent).is_some() => {
                    g.retry_stopped_fault(params, native, block)
                }
                Some((id, _)) => {
                    g.retained.review(g, params, review::Reader::Online(native), id, Inspection::Retained, |_, _| Ok(())).map(|_| ())
                }
                None => Ok(()),
            }
        } else {
            Ok(())
        };
        inbox.and(review).and(reviewed)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::local;
    use super::*;
    use kaspa_database::utils::get_kaspa_tempdir;

    #[test]
    fn post_start_stop_enables_selected_rechecks_without_a_remote_mount_or_recovery_request() {
        let temp = get_kaspa_tempdir();
        let guard = local(temp.path());
        assert!(!guard.needs_selected_read());
        guard.held.store(true, Ordering::Release);
        assert!(guard.needs_selected_read());
        assert!(guard.review.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn an_unpublished_staged_notice_is_visible_only_to_local_recovery() {
        let d = get_kaspa_tempdir();
        let root = d.path().canonicalize().unwrap();
        let id = Hash64::from_u64_word(33);
        let path = root.join(format!("staging-v1-notice-{id}"));
        fs::write(&path, b"partial").unwrap();
        let inbox = Inbox::local(root);
        assert_eq!(inbox.next().unwrap(), None);
        assert_eq!(inbox.scan(true).unwrap(), Some((id, path)));
    }

    #[test]
    fn only_local_unfinished_fault_intents_share_the_bounded_notice_scan() {
        let d = get_kaspa_tempdir();
        let root = d.path().canonicalize().unwrap();
        let block = Hash64::from_u64_word(34);
        let name = format!("{}{block}", super::super::persistence::FAULT);
        for prefix in ["", super::super::persistence::DATA] {
            fs::write(root.join(format!("{prefix}{name}")), b"existing").unwrap();
        }
        let intent = root.join(format!("{}{name}", super::super::persistence::INTENT));
        fs::write(&intent, b"pending").unwrap();
        let inbox = Inbox::local(root);
        assert_eq!(inbox.next().unwrap(), None);
        assert_eq!(inbox.scan(true).unwrap(), Some((block, intent)));
        assert_eq!(inbox.scan(true).unwrap(), None);
    }

    #[test]
    fn staged_mount_delivers_one_complete_notice_even_when_the_prefix_crosses_frames() {
        let id = Hash64::from_u64_word(7);
        let source = [PREFIX.as_slice(), &[3; 21]].concat();
        let size = source.len() as u32;
        for width in [1, 7, 8, 12, size - 1, size, size + 1] {
            assert_eq!(assemble(&mut source.as_slice(), id, size, width).unwrap(), source);
            assert!(assemble(&mut &source[..source.len() - 1], id, size, width).is_err());
        }
        assert!(assemble(&mut source.as_slice(), id, size, 0).is_err());
        // Two independent reads must not complete each other, even when a
        // retry presents the same cause and declared length.
        let (head, tail) = source.split_at(13);
        assert!(assemble(&mut &head[..], id, size, 7).is_err());
        assert!(assemble(&mut &tail[..], id, size, 7).is_err());
        assert_eq!(assemble(&mut source.as_slice(), id, size, 7).unwrap(), source);
        let mut substituted = source;
        substituted[0] ^= 1;
        assert!(assemble(&mut substituted.as_slice(), id, size, 7).is_err());
    }

    #[test]
    fn recovery_replay_hashes_the_exact_notice_and_local_references_consumed() {
        let tmp = get_kaspa_tempdir();
        let pin = local(tmp.path()).manifest;
        let h = Hash64::from_u64_word;
        let data = b"G2FAULT3-original".as_slice();
        let pos = Some((h(4), 0u32, 3u32));
        let bytes = borsh::to_vec(&(pin, h(2), h(3), pos, pin.roots.liabilities, h(5), data)).unwrap();
        let digest = kaspa_consensus_core::config::gc2_input::sha256_reader(bytes.as_slice()).unwrap();
        let check = |id, branch, position, paid, body: &[u8]| verify_review_original(&digest, pin, id, branch, position, paid, body);
        check(h(2), h(3), pos, h(5), data).unwrap();
        assert!(check(h(9), h(3), pos, h(5), data).is_err());
        assert!(check(h(2), h(9), pos, h(5), data).is_err());
        assert!(check(h(2), h(3), None, h(5), data).is_err());
        assert!(check(h(2), h(3), pos, h(9), data).is_err());
        assert!(check(h(2), h(3), pos, h(5), b"G2FAULT3-replaced").is_err());
    }

    #[test]
    fn mounted_notice_never_relays_local_references_or_a_rejected_or_duplicate_source() {
        let tmp = get_kaspa_tempdir();
        let guard = local(tmp.path());
        let h = Hash64::from_u64_word;
        let notice = b"G2FAULT3-synthetic-body";
        let loc = Some((h(4), 0u32, 3u32));
        let bytes =
            borsh::to_vec(&(guard.manifest, h(2), h(3), loc, guard.manifest.roots.liabilities, h(5), notice.as_slice())).unwrap();
        let (offset, location, branch, paid) = envelope(&bytes, guard.manifest, h(2), notice.len() as u32).unwrap();
        assert_eq!((branch, paid), (h(3), h(5)));
        assert_eq!(location, loc);
        for (branch, liabilities, paid) in [
            (Hash64::default(), guard.manifest.roots.liabilities, h(5)),
            (h(3), h(90), h(5)),
            (h(3), guard.manifest.roots.liabilities, Hash64::default()),
        ] {
            let malformed = borsh::to_vec(&(guard.manifest, h(2), branch, loc, liabilities, paid, notice.as_slice())).unwrap();
            assert!(envelope(&malformed, guard.manifest, h(2), 128).is_err());
        }
        let mut sent = None;
        relay_source(
            bytes.clone(),
            offset,
            h(6),
            |id, data| {
                assert_eq!(id, h(6));
                assert_eq!(data, notice);
                Ok(true)
            },
            |id, data| sent = Some((id, data)),
        )
        .unwrap();
        assert_eq!(sent, Some((h(6), notice.to_vec())));
        relay_source(bytes.clone(), offset, h(6), |_, _| Ok(false), |_, _| panic!()).unwrap();
        assert!(relay_source(bytes.clone(), offset, h(6), |_, _| Err(invalid("not selected")), |_, _| panic!()).is_err());
        assert!(envelope(&bytes, guard.manifest, h(9), 128).is_err());
        assert!(envelope(&bytes, ManifestV1 { generation: 9, ..guard.manifest }, h(2), 128).is_err());
        assert!(envelope(&bytes, guard.manifest, h(2), notice.len() as u32 - 1).is_err());
        assert!(envelope(&bytes[..bytes.len() - 1], guard.manifest, h(2), 128).is_err());
        let mut extended = bytes;
        extended.push(0);
        assert!(envelope(&extended, guard.manifest, h(2), 128).is_err());
        assert!(!guard.is_held());
    }

    #[test]
    #[cfg(unix)]
    fn notice_mount_excludes_local_stops_symlinks_and_replaced_directories() {
        let tmp = get_kaspa_tempdir();
        let parent = tmp.path().canonicalize().unwrap();
        let dir = parent.join("read-only");
        let local = parent.join("local");
        assert!(Inbox::open(&local, &local).is_err());
        assert!(Inbox::open(&parent, &local).is_err());
        let inbox = Inbox::open(&dir, &local).unwrap();
        assert!(inbox.next().is_err());
        fs::create_dir(&dir).unwrap();
        let h = Hash64::from_u64_word;
        fs::write(dir.join("stopped-v1"), [0; 64]).unwrap();
        fs::write(dir.join("conflicting-generation"), [0; 64]).unwrap();
        std::os::unix::fs::symlink(dir.join("stopped-v1"), dir.join(format!("notice-{}", h(17)))).unwrap();
        let name = dir.join(format!("notice-{}", h(23)));
        fs::write(&name, [3u8; 4]).unwrap();
        assert_eq!(inbox.next().unwrap(), Some((h(23), name)));
        assert_eq!(inbox.next().unwrap(), None);
        fs::rename(&dir, parent.join("retained")).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(inbox.next().is_err());
    }
}
