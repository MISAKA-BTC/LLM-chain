//! Local staging only. Never store keys, policy, verification results or a
//! quorum counter here. The caller reloads the current authenticated context,
//! manifest and live reservation independently of the untrusted staged bytes.
use super::{FrozenDecision, Hash64, Rejection, VoteBatch, blake2b_512_keyed};

#[derive(Clone, Copy)]
pub struct VoteReservation {
    /// The reservation owner must use a fresh ID on release/reallocation.
    pub id: Hash64,
    pub signature_bytes: usize,
    pub expires_daa: u64,
}

impl VoteReservation {
    fn check(self, daa: u64) -> Result<(), Rejection> {
        if self.id == Hash64::default() {
            return Err(Rejection::InsufficientReservation);
        }
        if daa > self.expires_daa {
            return Err(Rejection::ReservationExpired);
        }
        Ok(())
    }

    pub(super) fn checkpoint_id(self, batch: Hash64, data: &[u8]) -> Hash64 {
        let mut binding = Vec::with_capacity(3 * 64 + 16);
        binding.extend_from_slice(batch.as_byte_slice());
        binding.extend_from_slice(self.id.as_byte_slice());
        binding.extend_from_slice(&(self.signature_bytes as u64).to_be_bytes());
        binding.extend_from_slice(&self.expires_daa.to_be_bytes());
        binding.extend_from_slice(blake2b_512_keyed(b"MISAKA/local/vote-parts/v1", data).as_byte_slice());
        blake2b_512_keyed(b"MISAKA/local/vote-checkpoint/v1", &binding)
    }
}

impl<'a> VoteBatch<'a> {
    pub(super) fn check_reservation(&self, daa: u64) -> Result<(), Rejection> {
        if let Some(reservation) = self.reservation {
            reservation.check(daa)?;
        }
        Ok(())
    }

    /// Only batches tied to an identified live reservation can be checkpointed.
    pub fn open_reserved(
        context: FrozenDecision<'a>,
        daa: u64,
        batch_id: Hash64,
        rows: &[(u8, Hash64)],
        reservation: VoteReservation,
    ) -> Result<Self, Rejection> {
        reservation.check(daa)?;
        let mut batch = Self::open(context, daa, batch_id, rows, reservation.signature_bytes)?;
        batch.reservation = Some(reservation);
        Ok(batch)
    }

    /// Retain the latest ID in the caller's journal. Store just the received
    /// seat indices and their fixed-size signatures, in canonical order.
    /// No empty slots, declared sizes, or cached approval are persisted.
    pub fn checkpoint(&self, daa: u64) -> Result<(Hash64, Vec<u8>), Rejection> {
        self.context.check_window(daa)?;
        let reservation = self.reservation.ok_or(Rejection::InsufficientReservation)?;
        reservation.check(daa)?;
        let count = self.parts.iter().flatten().count();
        if count == 0 {
            return Err(Rejection::IncompleteBatch);
        }
        // At most 64 entries of one index and a signature pair each.
        let mut data = Vec::with_capacity(count * (1 + self.len));
        for (&(seat, _), part) in self.manifest.rows.iter().zip(&self.parts) {
            if let Some(bytes) = part {
                data.push(seat);
                data.extend_from_slice(bytes);
            }
        }
        Ok((reservation.checkpoint_id(self.manifest.id, &data), data))
    }

    /// Bound the input before hashing or copying. A checkpoint ID detects
    /// substitution and stale data only when fetched independently. Even a
    /// matching ID confers no authority: replay every seat through receive(),
    /// then use the normal operation-specific verifier before acceptance.
    pub fn restore(
        current: FrozenDecision<'a>,
        daa: u64,
        batch_id: Hash64,
        rows: &[(u8, Hash64)],
        reservation: VoteReservation,
        checkpoint_id: Hash64,
        data: &[u8],
    ) -> Result<Self, Rejection> {
        let mut batch = Self::open_reserved(current, daa, batch_id, rows, reservation)?;
        let width = 1 + batch.len;
        if data.is_empty()
            || data.len() > rows.len() * width
            || !data.len().is_multiple_of(width)
            || reservation.checkpoint_id(batch_id, data) != checkpoint_id
        {
            return Err(Rejection::InvalidCheckpoint);
        }
        let mut prior = None;
        for row in data.chunks_exact(width) {
            let seat = row[0];
            if prior.is_some_and(|p| p >= seat) {
                return Err(Rejection::InvalidCheckpoint);
            }
            batch.receive(daa, batch_id, seat, &row[1..])?;
            prior = Some(seat);
        }
        Ok(batch)
    }
}
