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
            || !(self.payload.starts_with(crypto::PUBLIC_TAG) || self.payload.starts_with(crypto::READY_TAG))
        {
            return Err(bad("invalid immutable resident outbox entry"));
        }
        Ok(())
    }
}

impl ActiveWorker {
    pub(super) fn restore_outbox(&mut self) -> io::Result<()> {
        let mut gap = false;
        let mut bytes = 0u64;
        for index in 0..self.authority.terms.maximum_actions {
            let Some(raw) = bounded_packet(&self.root.join(format!("fast-cycle-outbox-{index}")), MAX_OUTBOX_PACKET + 512)? else {
                gap = true;
                continue;
            };
            if gap {
                return Err(bad("SigningStateUncertain: resident outbox journal has a gap"));
            }
            let row: Pending = borsh::from_slice(&raw)?;
            row.validate()?;
            retain_once(&self.root, &format!("fast-cycle-outbox-index-{}", row.action), &(index as u64).to_le_bytes())?;
            bytes = bytes.checked_add(row.payload.len() as u64).ok_or_else(|| bad("resident outbox extent overflow"))?;
            if bytes > self.authority.terms.maximum_signed_bytes
                || !(self.authority.terms.first_sequence..self.authority.terms.end_sequence_exclusive).contains(&row.sequence)
                || self.pending.insert(row.action, row).is_some()
            {
                return Err(bad("resident outbox exceeds original finite authority"));
            }
            self.outbox_count += 1;
        }
        // Completed entries are rechecked against the current native branch.
        // A local completion marker can never suppress recovery after a reorg.
        Ok(())
    }
    pub(super) fn retain_pending(&mut self, pending: Pending) -> io::Result<()> {
        pending.validate()?;
        if let Some(old) = self.pending.get(&pending.action) {
            return if old == &pending { Ok(()) } else { Err(bad("SigningStateUncertain: resident payload changed")) };
        }
        if self.pending.len() >= self.authority.terms.maximum_pending_packets as usize
            || self.outbox_count >= self.authority.terms.maximum_actions as usize
        {
            return Err(bad("finite resident outbox capacity exceeded"));
        }
        // A regenerated exact custody packet must reuse the original entry,
        // including after accepted/expired reconciliation removed it from RAM.
        let reference = format!("fast-cycle-outbox-index-{}", pending.action);
        if let Some(raw) = bounded_packet(&self.root.join(&reference), 8)? {
            let index = u64::from_le_bytes(raw.as_slice().try_into().map_err(|_| bad("invalid outbox index"))?);
            let old = bounded_packet(&self.root.join(format!("fast-cycle-outbox-{index}")), MAX_OUTBOX_PACKET + 512)?
                .ok_or_else(|| bad("SigningStateUncertain: outbox index lost its payload"))?;
            if borsh::from_slice::<Pending>(&old)? != pending {
                return Err(bad("SigningStateUncertain: repeated trial changed its retained payload"));
            }
        } else {
            let index = self.outbox_count as u64;
            retain_once(&self.root, &format!("fast-cycle-outbox-{index}"), &borsh::to_vec(&pending)?)?;
            // The sequential row is authoritative. A crash before this index
            // is repaired on restoration without creating another signature.
            retain_once(&self.root, &reference, &index.to_le_bytes())?;
            self.outbox_count += 1;
        }
        self.pending.insert(pending.action, pending);
        Ok(())
    }
    fn disposition(&self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64, row: &Pending) -> io::Result<PacketDispositionV1> {
        view::packet_disposition(
            native,
            &self.params,
            tip,
            epoch,
            row.lease,
            row.sequence,
            row.round,
            self.authority.terms.holder,
            &row.payload,
        )
    }
    fn reconciled(&mut self, row: &Pending, tip: Hash64, status: PacketDispositionV1) -> io::Result<()> {
        let evidence = match status {
            PacketDispositionV1::Accepted { block } => (1u8, block),
            PacketDispositionV1::Expired => (2u8, tip),
            _ => return Err(bad("pending payload has no native disposition")),
        };
        let name = format!("fast-cycle-outbox-first-observation-{}", row.action);
        if bounded_packet(&self.root.join(&name), 65)?.is_none() {
            retain_once(&self.root, &name, &borsh::to_vec(&evidence)?)?;
        }
        self.pending.remove(&row.action);
        Ok(())
    }
    pub(super) fn next_dispatch(&mut self, native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<Option<Pending>> {
        self.authority.check_dispatch(native.get_virtual_daa_score())?;
        // One bounded turn also drains stale entries restored after restart.
        for _ in 0..64 {
            if self.pending.is_empty() {
                return Ok(None);
            }
            let index = self.next_packet % self.pending.len();
            let row = self.pending.values().nth(index).cloned().ok_or_else(|| bad("resident outbox cursor changed"))?;
            self.next_packet = index + 1;
            match self.disposition(native, tip, epoch, &row)? {
                PacketDispositionV1::Ready => return Ok(Some(row)),
                PacketDispositionV1::Accepted { block } => self.reconciled(&row, tip, PacketDispositionV1::Accepted { block })?,
                PacketDispositionV1::Expired => self.reconciled(&row, tip, PacketDispositionV1::Expired)?,
                PacketDispositionV1::Waiting => {}
            }
        }
        Ok(None)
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
}
