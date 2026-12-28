//! Durable payload outbox consumed by the ordinary holder fee dispatcher.
//! Publication success is observed only from the native accepted packet rows.
use super::*;
use kaspa_consensus_core::palw_fast_worker_v1::PacketDispositionV1;

const MAX_OUTBOX_PACKET: usize = 8 << 20;

impl Pending {
    fn validate(&self) -> io::Result<()> {
        let expected = digest(&borsh::to_vec(&(self.lease, self.sequence, self.round, &self.name))?);
        if self.action != expected
            || self.lease == Hash64::default()
            || self.round == Hash64::default()
            || self.name.is_empty()
            || self.name.len() > 255
            || !self.name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
            || self.payload.is_empty()
            || self.payload.len() > MAX_OUTBOX_PACKET
            || !(self.payload.starts_with(crypto::PUBLIC_TAG) || self.payload.starts_with(crypto::READY_TAG)
                || self.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_release::SHORT_TAG)
                || self.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_release::RELEASE_TAG)
                || self.payload.starts_with(kaspa_consensus_core::palw_tb1::fast_cycle_release::CERTIFICATE_TAG))
        {
            return Err(bad("invalid immutable resident outbox entry"));
        }
        Ok(())
    }
}

/// Load the immutable sequential journal; indexes are repairable caches.
fn load_outbox(
    root: &Path,
    maximum_actions: u32,
    maximum_signed_bytes: u64,
    sequences: std::ops::Range<u64>,
) -> io::Result<(BTreeMap<Hash64, Pending>, usize)> {
    let mut gap = false;
    let mut bytes = 0u64;
    let mut pending = BTreeMap::new();
    let mut outbox_count = 0usize;
    for index in 0..maximum_actions {
        let Some(raw) = bounded_packet(&root.join(format!("fast-cycle-outbox-{index}")), MAX_OUTBOX_PACKET + 512)? else {
            gap = true;
            continue;
        };
        if gap {
            return Err(bad("SigningStateUncertain: resident outbox journal has a gap"));
        }
        let row: Pending = borsh::from_slice(&raw)?;
        row.validate()?;
        // A history gap can force many consecutive replays. Do not create
        // and sync a temporary file per already indexed action on each one.
        let name = format!("fast-cycle-outbox-index-{}", row.action);
        let expected = u64::from(index).to_le_bytes();
        match bounded_packet(&root.join(&name), expected.len())? {
            Some(bytes) if bytes.as_slice() != expected.as_slice() => {
                return Err(bad("SigningStateUncertain: restored outbox index differs from its journal"));
            }
            Some(_) => (),
            None => retain_once(root, &name, &expected)?,
        }
        bytes = bytes.checked_add(row.payload.len() as u64).ok_or_else(|| bad("resident outbox extent overflow"))?;
        if bytes > maximum_signed_bytes || !sequences.contains(&row.sequence) || pending.insert(row.action, row).is_some() {
            return Err(bad("resident outbox exceeds original finite authority"));
        }
        outbox_count += 1;
    }
    // A previous index persist may have stopped before syncing its directory.
    if outbox_count != 0 {
        std::fs::File::open(root)?.sync_all()?;
    }
    Ok((pending, outbox_count))
}

fn retain_outbox(root: &Path, pending: &Pending, next_index: usize, maximum_actions: u32) -> io::Result<usize> {
    pending.validate()?;
    let reference = format!("fast-cycle-outbox-index-{}", pending.action);
    if let Some(raw) = bounded_packet(&root.join(&reference), 8)? {
        let index = u64::from_le_bytes(raw.as_slice().try_into().map_err(|_| bad("invalid outbox index"))?);
        if index >= next_index as u64 {
            return Err(bad("SigningStateUncertain: outbox index lies outside the restored journal"));
        }
        let old = bounded_packet(&root.join(format!("fast-cycle-outbox-{index}")), MAX_OUTBOX_PACKET + 512)?
            .ok_or_else(|| bad("SigningStateUncertain: outbox index lost its payload"))?;
        if borsh::from_slice::<Pending>(&old)? != *pending {
            return Err(bad("SigningStateUncertain: repeated trial changed its retained payload"));
        }
        return Ok(next_index);
    }
    // The action budget limits new signatures. Replaying a retained packet
    // after native rollback must not consume a second action.
    if next_index >= maximum_actions as usize {
        return Err(bad("finite resident outbox action capacity exceeded"));
    }
    retain_once(root, &format!("fast-cycle-outbox-{next_index}"), &borsh::to_vec(pending)?)?;
    // The sequential row is authoritative. A crash before this index is
    // repaired on restoration without creating another signature.
    retain_once(root, &reference, &(next_index as u64).to_le_bytes())?;
    Ok(next_index + 1)
}

// One visit per action at a selected tip, including after the prior cursor
// was retired. A restored journal can be larger than the active packet cap.
fn dispatch_pass(pending: &BTreeMap<Hash64, Pending>, last: Option<Hash64>) -> Vec<Hash64> {
    use std::ops::Bound::{Excluded, Unbounded};
    let start = last.map_or(Unbounded, Excluded);
    pending
        .range((start, Unbounded))
        .chain(last.into_iter().flat_map(|action| pending.range(..=action)))
        .take(64)
        .map(|(&action, _)| action)
        .collect()
}

/// This observation can only preserve a cache or a transient dialogue.
/// Unknown ancestry discards both. It never grants dispatch or proves
/// acceptance. A missing current endpoint is a global retry, not a fork.
pub(super) fn extends_selection(
    native: &dyn ConsensusApi,
    previous: (Hash64, u64),
    current: (Hash64, u64),
    resident: bool,
) -> io::Result<bool> {
    if previous.1 != current.1 {
        return Ok(false);
    }
    if resident {
        return match native.palw_gc2_checked_ancestor_v1(previous.0, current.0) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock && previous.0 != current.0 => {
                // An unavailable link or a bounded walk in progress cannot
                // distinguish a replacement branch from a pruned old tip.
                if !native.palw_gc2_checked_ancestor_v1(current.0, current.0)? {
                    return Err(bad("resident history rejected its own current endpoint"));
                }
                Ok(false)
            }
            result => result,
        };
    }
    match native.is_chain_ancestor_of(previous.0, current.0) {
        Ok(extends) => Ok(extends),
        Err(ConsensusError::HeaderNotFound(hash) | ConsensusError::BlockNotFound(hash) | ConsensusError::MissingData(hash))
            if hash == previous.0 && hash != current.0 => Ok(false),
        Err(error) => Err(io::Error::other(error)),
    }
}

// A record-local history wait spends one visit. A moving selected tip or
// import epoch still aborts the whole pass, including a prior Ready result.
fn dispatch_status(
    result: io::Result<PacketDispositionV1>,
    current: impl FnOnce() -> io::Result<()>,
) -> io::Result<PacketDispositionV1> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            current()?;
            Ok(PacketDispositionV1::Waiting)
        }
        result => result,
    }
}

// A replay can lose a phase cut, a freeze or the entire round. Its ordinary
// preview may then remain Waiting even after the selected lease has released
// all four seats. Group only native waits from this bounded pass, never a
// WouldBlock which dispatch_status merely translated to a scheduling hint.
#[derive(Default)]
struct NativeWaits(BTreeMap<Hash64, Vec<(Hash64, u64)>>);

impl NativeWaits {
    fn observe(&mut self, row: &Pending, result: &io::Result<PacketDispositionV1>) {
        if matches!(result, Ok(PacketDispositionV1::Waiting)) {
            self.0.entry(row.lease).or_default().push((row.action, row.sequence));
        }
    }

    fn closed_actions(&self, mut closed: impl FnMut(Hash64) -> io::Result<Option<std::ops::Range<u64>>>) -> io::Result<Vec<Hash64>> {
        let mut retired = Vec::new();
        for (&lease, actions) in &self.0 {
            let Some(range) = closed(lease)? else { continue };
            for &(action, sequence) in actions {
                if !range.contains(&sequence) {
                    return Err(bad("resident wait is outside its closed lease"));
                }
                retired.push(action);
            }
        }
        Ok(retired)
    }

    fn retire(self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, worker: &mut ActiveWorker) -> io::Result<()> {
        if self.0.is_empty() { return Ok(()); }
        view::current(native, tip, epoch)?;
        let mut actions = None;
        let read = native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
            if actions.is_some() || point.block != tip {
                return Err(bad("resident closure read differs from selected parent"));
            }
            actions = Some(self.closed_actions(|id| {
                let Some(row) = state.fast_cycle_lease(id)? else { return Ok(None) };
                if !row.closed() { return Ok(None); }
                if row.lease.profile != worker.authority.terms.profile || point.daa_score < row.lease.original_evidence_until_exclusive_daa {
                    return Err(bad("resident closure differs from its original profile or horizon"));
                }
                Ok(Some(row.lease.first_sequence..row.lease.end_sequence_exclusive))
            })?);
            Ok(())
        });
        if let Err(error) = read {
            if error.kind() != io::ErrorKind::WouldBlock { return Err(error); }
            // An optional cleanup read must not suppress a ready sibling.
            return view::current(native, tip, epoch);
        }
        view::current(native, tip, epoch)?;
        // No acceptance/expiry observation or reservation release. A fork or
        // restart reopens the immutable outbox and evaluates the lease anew.
        for action in actions.ok_or(io::ErrorKind::WouldBlock)? {
            worker.pending.remove(&action);
        }
        Ok(())
    }
}

impl ActiveWorker {
    pub(super) fn restore_outbox(&mut self) -> io::Result<()> {
        let terms = &self.authority.terms;
        let (pending, outbox_count) = load_outbox(
            &self.root,
            terms.maximum_actions,
            terms.maximum_signed_bytes,
            terms.first_sequence..terms.end_sequence_exclusive,
        )?;
        self.authority.check_restored(&pending)?;
        if outbox_count < self.outbox_count {
            return Err(bad("SigningStateUncertain: resident outbox lost retained actions"));
        }
        // Publish the reconstructed view only after every immutable entry has
        // passed validation. A bad suffix cannot discard the previous view.
        self.pending = pending;
        self.outbox_count = outbox_count;
        // Keep the rotation hint only. Repeated gaps followed by outbox
        // restores must not restart every bounded scan at the first key.
        // Native accepted/expired observations are reversible, never authority
        // to remove an immutable signed packet from future branch recovery.
        Ok(())
    }
    /// Observations may be rolled back while signatures and their payloads may
    /// not. Re-read the bounded immutable outbox whenever native selection or
    /// pruning import moves to another branch, even without a process restart.
    pub(super) fn reconcile_selection(&mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<()> {
        view::current(native, tip, epoch)?;
        if let Some(previous) = self.last_selection
            && !extends_selection(
                native,
                previous,
                (tip, epoch),
                self.params.palw_resident_service_v3.is_some_and(|at| native.get_virtual_daa_score() >= at),
            )?
        {
            self.restore_outbox()?;
        }
        view::current(native, tip, epoch)?;
        self.last_selection = Some((tip, epoch));
        Ok(())
    }
    pub(super) fn retain_pending(&mut self, pending: Pending) -> io::Result<()> {
        pending.validate()?;
        if let Some(old) = self.pending.get(&pending.action) {
            return if old == &pending { Ok(()) } else { Err(bad("SigningStateUncertain: resident payload changed")) };
        }
        if self.pending.len() >= self.authority.terms.maximum_pending_packets as usize {
            return Err(bad("finite resident outbox capacity exceeded"));
        }
        // Reuse the original signed bytes even after accepted/expired
        // reconciliation removed this packet from the reversible RAM view.
        self.outbox_count = retain_outbox(&self.root, &pending, self.outbox_count, self.authority.terms.maximum_actions)?;
        self.pending.insert(pending.action, pending);
        Ok(())
    }
    fn disposition(&self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, row: &Pending) -> io::Result<PacketDispositionV1> {
        view::retained_packet_disposition(
            native,
            &self.params,
            tip,
            epoch,
            row.lease,
            row.sequence,
            row.round,
            self.authority.terms.holder,
            &row.name,
            &row.payload,
        )
    }
    fn reconciled(&mut self, action: Hash64, tip: Hash64, status: PacketDispositionV1) -> io::Result<()> {
        let evidence = match status {
            PacketDispositionV1::Accepted { block } => (1u8, block),
            PacketDispositionV1::Expired => (2u8, tip),
            _ => return Err(bad("pending payload has no native disposition")),
        };
        let name = format!("fast-cycle-outbox-first-observation-{action}");
        if bounded_packet(&self.root.join(&name), 65)?.is_none() {
            retain_once(&self.root, &name, &borsh::to_vec(&evidence)?)?;
        }
        self.pending.remove(&action);
        Ok(())
    }
    pub(super) fn next_dispatch(&mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<Option<Pending>> {
        self.reconcile_selection(native, tip, epoch)?;
        self.authority.check_dispatch(native.get_virtual_daa_score())?;
        let capacity = self.authority.terms.maximum_pending_packets as usize;
        let mut selected = None;
        let previous = self.last_packet;
        let mut waits = NativeWaits::default();
        for action in dispatch_pass(&self.pending, previous) {
            // Don't wrap a cleanup probe past the previous stop. A failed
            // disposition gets its own normal turn and cannot turn a second
            // pass into a permanent barrier for the preceding ready row.
            if selected.is_some() && Some(action) == previous { break; }
            let row = self.pending.get(&action).ok_or_else(|| bad("resident outbox cursor changed"))?;
            // A restart or branch change reloads even old, settled packets.
            // Under pressure keep the first send turn, but use the rest of
            // this same bounded pass to recover room for the next round.
            if selected.is_none() { self.last_packet = Some(action); }
            let disposition = self.disposition(native, tip, epoch, row);
            if self.pending.len() >= capacity {
                waits.observe(row, &disposition);
            }
            let status = dispatch_status(disposition, || view::current(native, tip, epoch))?;
            match status {
                PacketDispositionV1::Ready => {
                    selected.get_or_insert(action);
                }
                status @ (PacketDispositionV1::Accepted { .. } | PacketDispositionV1::Expired) => {
                    self.reconciled(action, tip, status)?;
                }
                PacketDispositionV1::Waiting => {}
            }
            if selected.is_some() && self.pending.len() < capacity { break; }
        }
        if self.pending.len() >= capacity {
            waits.retire(native, tip, epoch, self)?;
        }
        let Some(action) = selected else { return Ok(None) };
        view::current(native, tip, epoch)?;
        self.authority.check_dispatch(native.get_virtual_daa_score())?;
        let row = self.pending.get(&action).ok_or_else(|| bad("resident dispatch lost selected packet"))?;
        Ok(Some(row.clone()))
    }
}

impl Worker {
    pub(in crate::palw_tb1_holder::successor_exchange) fn fundable_packet(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
    ) -> io::Result<Option<(Hash64, Hash64, Pending)>> {
        view::current(native, tip, epoch)?;
        if !self.ready(tip, epoch)? {
            return Ok(None);
        }
        let active = self.active.as_mut().ok_or_else(|| bad("resident dispatcher lost authority"))?;
        Ok(active.next_dispatch(native, tip, epoch)?.map(|row| (active.authority.id(), active.authority.terms.holder, row)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_outbox_identity_rejects_retargeted_or_renamed_trial() {
        let h = Hash64::from_u64_word;
        let mut row = Pending {
            lease: h(1),
            sequence: 4,
            round: h(2),
            action: h(3),
            name: "consistent-0".into(),
            payload: crypto::PUBLIC_TAG.to_vec(),
        };
        row.action = digest(&borsh::to_vec(&(row.lease, row.sequence, row.round, &row.name)).unwrap());
        assert!(row.validate().is_ok());
        row.round = h(9);
        assert!(row.validate().is_err());
        row.round = h(2);
        row.name.push('/');
        assert!(row.validate().is_err());
    }
    fn packet(sequence: u64) -> Pending {
        let h = Hash64::from_u64_word;
        let mut row = Pending {
            lease: h(1), sequence, round: h(2), action: h(3), name: "consistent-0".into(), payload: crypto::PUBLIC_TAG.to_vec(),
        };
        row.action = digest(&borsh::to_vec(&(row.lease, row.sequence, row.round, &row.name)).unwrap());
        row
    }

    #[test]
    fn waiting_packets_are_checked_once_and_retirement_preserves_the_next_turn() {
        let mut rows: BTreeMap<_, _> = (0..70).map(packet).map(|row| (row.action, row)).collect();
        let ordered: Vec<_> = rows.keys().copied().collect();
        let pass = dispatch_pass(&rows, None);
        assert_eq!(pass, ordered[..64]);
        let last = *pass.last().unwrap();
        rows.remove(&last);
        let resumed = dispatch_pass(&rows, Some(last));
        assert_eq!(&resumed[..6], &ordered[64..]);
        assert_eq!(&resumed[6..], &ordered[..58]);
        rows.retain(|id, _| *id == ordered[0]);
        assert_eq!(dispatch_pass(&rows, Some(ordered[0])), vec![ordered[0]]);
    }

    #[test]
    fn full_restored_outbox_can_drop_only_normal_waits_for_a_confirmed_closed_lease() {
        use PacketDispositionV1::{Ready, Waiting};
        let root = tempfile::tempdir().unwrap();
        let mut waits = NativeWaits::default();
        let mut count = 0;
        for n in 4..8 {
            let row = packet(n);
            count = retain_outbox(root.path(), &row, count, 4).unwrap();
        }
        let (mut rows, _) = load_outbox(root.path(), 4, 1024, 4..8).unwrap();
        for row in rows.values() {
            let status = match row.sequence {
                4 | 5 => Ok(Waiting),
                6 => Err(io::ErrorKind::WouldBlock.into()),
                _ => Ok(Ready),
            };
            waits.observe(row, &status);
        }
        assert!(waits.closed_actions(|_| Ok(None)).unwrap().is_empty());
        assert!(waits.closed_actions(|_| Ok(Some(4..5))).is_err());
        let mut reads = 0;
        let retired = waits.closed_actions(|lease| {
            assert_eq!(lease, packet(4).lease);
            reads += 1;
            Ok(Some(4..8))
        }).unwrap();
        assert_eq!(reads, 1);
        for action in retired { rows.remove(&action); }
        assert_eq!(rows.len(), 2);
        assert!(rows.contains_key(&packet(6).action) && rows.contains_key(&packet(7).action));
        let (reloaded, restored) = load_outbox(root.path(), 4, 1024, 4..8).unwrap();
        assert_eq!((reloaded.len(), restored), (4, count));
        assert!(retain_outbox(root.path(), &packet(8), restored, 4).is_err());
    }

    #[test]
    fn incomplete_closure_scan_never_returns_a_partial_retirement() {
        let mut waits = NativeWaits::default();
        let h = Hash64::from_u64_word;
        for lease in [h(1), h(2)] {
            let mut row = Pending { lease, ..packet(4) };
            row.action = digest(&borsh::to_vec(&(row.lease, row.sequence, row.round, &row.name)).unwrap());
            waits.observe(&row, &Ok(PacketDispositionV1::Waiting));
        }
        let first = *waits.0.keys().next().unwrap();
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::WouldBlock] {
            let result = waits.closed_actions(|id| if id == first { Ok(Some(4..5)) } else { Err(kind.into()) });
            assert_eq!(result.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn action_limit_allows_exact_recovery_but_never_a_second_signature() {
        let root = tempfile::tempdir().unwrap();
        let original = packet(4);
        let count = retain_outbox(root.path(), &original, 0, 1).unwrap();
        assert_eq!(count, 1);
        let before = std::fs::read(root.path().join("fast-cycle-outbox-0")).unwrap();
        assert_eq!(retain_outbox(root.path(), &original, count, 1).unwrap(), count);
        let mut changed = original.clone();
        changed.payload.push(1);
        assert!(retain_outbox(root.path(), &changed, count, 1).is_err());
        assert!(retain_outbox(root.path(), &packet(5), count, 1).is_err());
        assert_eq!(std::fs::read(root.path().join("fast-cycle-outbox-0")).unwrap(), before);
        assert!(!root.path().join("fast-cycle-outbox-1").exists());
    }

    #[test]
    fn restored_outbox_rechecks_existing_indexes_and_never_replaces_a_conflict() {
        let root = tempfile::tempdir().unwrap();
        let row = packet(4);
        retain_outbox(root.path(), &row, 0, 2).unwrap();
        let path = root.path().join(format!("fast-cycle-outbox-index-{}", row.action));
        assert_eq!(load_outbox(root.path(), 2, 1024, 4..6).unwrap().1, 1);
        for wrong in [vec![0], 1u64.to_le_bytes().to_vec(), vec![0; 9]] {
            std::fs::write(&path, &wrong).unwrap();
            assert!(load_outbox(root.path(), 2, 1024, 4..6).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), wrong);
        }
    }

    #[test]
    fn branch_recovery_reloads_observed_packets_and_repairs_only_the_index() {
        let root = tempfile::tempdir().unwrap();
        let original = packet(4);
        retain_outbox(root.path(), &original, 0, 2).unwrap();
        let (mut pending, count) = load_outbox(root.path(), 2, 1024, 4..6).unwrap();
        assert_eq!(count, 1);
        pending.remove(&original.action); // Accepted on the prior branch.
        assert!(pending.is_empty());
        std::fs::remove_file(root.path().join(format!("fast-cycle-outbox-index-{}", original.action))).unwrap();
        let (recovered, count) = load_outbox(root.path(), 2, 1024, 4..6).unwrap();
        assert!(recovered.get(&original.action) == Some(&original));
        assert_eq!(count, 1);
        assert_eq!(retain_outbox(root.path(), &original, count, 1).unwrap(), 1);
        assert!(load_outbox(root.path(), 2, 1024, 5..6).is_err());
        std::fs::write(root.path().join("fast-cycle-outbox-1"), borsh::to_vec(&packet(5)).unwrap()).unwrap();
        std::fs::remove_file(root.path().join("fast-cycle-outbox-0")).unwrap();
        assert!(load_outbox(root.path(), 2, 1024, 4..6).is_err());
    }

    #[test]
    fn resident_ancestry_gap_discards_cache_and_socket_only_with_a_live_endpoint() {
        struct History {
            edge: io::Result<bool>,
            endpoint: io::Result<bool>,
        }
        impl ConsensusApi for History {
            fn palw_gc2_checked_ancestor_v1(&self, low: Hash64, high: Hash64) -> io::Result<bool> {
                assert_eq!(high, Hash64::from_u64_word(12));
                let result = if low == high { &self.endpoint } else { &self.edge };
                result.as_ref().copied().map_err(|e| io::Error::from(e.kind()))
            }
        }

        let old = (Hash64::from_u64_word(11), 2);
        let now = (Hash64::from_u64_word(12), 2);
        let wait = || Err(io::Error::from(io::ErrorKind::WouldBlock));
        let history = History { edge: wait(), endpoint: Ok(true) };
        assert!(!extends_selection(&history, old, now, true).unwrap());
        for edge in [true, false] {
            let reader = History { edge: Ok(edge), endpoint: wait() };
            assert_eq!(extends_selection(&reader, old, now, true).unwrap(), edge);
            assert!(!extends_selection(&reader, old, (now.0, 3), true).unwrap());
        }
        let unavailable = History { edge: wait(), endpoint: wait() };
        for from in [old, now] {
            assert_eq!(extends_selection(&unavailable, from, now, true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }
        let broken = History { edge: Err(io::ErrorKind::InvalidData.into()), endpoint: Ok(true) };
        assert_eq!(extends_selection(&broken, old, now, true).unwrap_err().kind(), io::ErrorKind::InvalidData);
        let broken_tip = History { edge: wait(), endpoint: Err(io::ErrorKind::PermissionDenied.into()) };
        assert_eq!(extends_selection(&broken_tip, old, now, true).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn history_wait_does_not_cancel_a_ready_sibling_but_stale_views_and_bad_records_abort() {
        use PacketDispositionV1::{Ready, Waiting};
        let wait = || Err(io::Error::from(io::ErrorKind::WouldBlock));
        assert_eq!(dispatch_status(wait(), || Ok(())).unwrap(), Waiting);
        assert_eq!(dispatch_status(Ok(Ready), || panic!("already checked")).unwrap(), Ready);
        assert_eq!(dispatch_status(wait(), || Err(io::ErrorKind::WouldBlock.into())).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        for kind in [io::ErrorKind::InvalidData, io::ErrorKind::PermissionDenied, io::ErrorKind::NotFound] {
            assert_eq!(dispatch_status(Err(kind.into()), || panic!("hard failure")).unwrap_err().kind(), kind);
        }
    }
}
