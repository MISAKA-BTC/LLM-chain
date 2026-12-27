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
        retain_once(root, &format!("fast-cycle-outbox-index-{}", row.action), &(index as u64).to_le_bytes())?;
        bytes = bytes.checked_add(row.payload.len() as u64).ok_or_else(|| bad("resident outbox extent overflow"))?;
        if bytes > maximum_signed_bytes || !sequences.contains(&row.sequence) || pending.insert(row.action, row).is_some() {
            return Err(bad("resident outbox exceeds original finite authority"));
        }
        outbox_count += 1;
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

/// Selection is only an observation cache. A pruned *previous* tip is
/// enough to invalidate it, never to infer that any packet was accepted.
/// Fail closed for a missing current tip or an unrelated storage error.
fn needs_restore(
    native: &dyn ConsensusApi,
    previous: (Hash64, u64),
    current: (Hash64, u64),
) -> io::Result<bool> {
    use kaspa_consensus_core::errors::consensus::ConsensusError;
    if previous.1 != current.1 {
        return Ok(true);
    }
    match native.is_chain_ancestor_of(previous.0, current.0) {
        Ok(extends) => Ok(!extends),
        Err(ConsensusError::HeaderNotFound(hash) | ConsensusError::BlockNotFound(hash) | ConsensusError::MissingData(hash))
            if hash == previous.0 && hash != current.0 => Ok(true),
        Err(error) => Err(io::Error::other(error)),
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
        self.last_packet = None;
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
            && needs_restore(native, previous, (tip, epoch))?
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
            match self.disposition(native, tip, epoch, row)? {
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

}
