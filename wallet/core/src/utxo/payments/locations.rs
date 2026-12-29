//! Optional suffix inside the existing payment checksum. Keep the main
//! outbox bytes unchanged until the first verified source is available.
//! Unix enrollment parses the same bounded suffix in payment_store.rs.
use super::{Error, Payment, Result, State, TransactionId};
use borsh::{BorshDeserialize, BorshSerialize};
use sha2::{Digest, Sha256};

const TAG: &[u8; 8] = b"PAYLOC01";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Location {
    pub block: TransactionId,
    pub parent: TransactionId,
    pub source: TransactionId,
    pub source_index: u32,
    // Position in this accepting block's RPC list, including coinbase.
    // The sorted ID commitment alone does not certify execution order.
    pub accepted_index: u32,
    pub accepting_daa: u64,
    pub packet: [u8; 32],
}

#[derive(Default, Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Locations {
    pub selected: Option<Location>,
    pub revoked: Option<Location>,
}

fn invalid() -> Error {
    Error::custom("invalid payment source location")
}

impl Location {
    pub(super) fn checked(
        row: &Payment,
        block: TransactionId,
        parent: TransactionId,
        source: TransactionId,
        source_index: usize,
        accepted_index: usize,
        accepting_daa: u64,
    ) -> Result<Self> {
        let location = Self {
            block,
            parent,
            source,
            accepting_daa,
            source_index: source_index.try_into().map_err(|_| invalid())?,
            accepted_index: accepted_index.try_into().map_err(|_| invalid())?,
            packet: Sha256::digest(borsh::to_vec(&row.original)?).into(),
        };
        location.check_shape()?;
        Ok(location)
    }

    pub(super) fn check_original(&self, row: &Payment) -> Result<()> {
        self.check_shape()?;
        if row.phase.signing_fee().is_some() || Sha256::digest(borsh::to_vec(&row.original)?)[..] != self.packet {
            return Err(invalid());
        }
        Ok(())
    }

    fn check_shape(&self) -> Result<()> {
        if [self.block, self.parent, self.source].contains(&TransactionId::default())
            || self.block == self.parent
            || self.block == self.source
            || self.source_index == 0
            || self.accepted_index == 0
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn receipt(self) -> serde_json::Value {
        serde_json::json!({
            "acceptingBlock": self.block, "selectedParent": self.parent, "acceptingDaa": self.accepting_daa.to_string(),
            "sourceBlock": self.source, "sourceIndex": self.source_index, "acceptedListIndex": self.accepted_index,
            "packetSha256": faster_hex::hex_string(&self.packet),
        })
    }
}

impl Payment {
    pub(super) fn validate_locations(&self) -> Result<()> {
        let locations = self.locations;
        if locations == Locations::default() {
            return Ok(());
        }
        for (location, expected) in [(locations.selected, self.selected.map(|p| p.0)), (locations.revoked, self.revoked)] {
            let Some(place) = location else { continue };
            place.check_original(self)?;
            if Some(place.block) != expected {
                return Err(invalid());
            }
        }
        if let (Some(current), Some((_, observed))) = (locations.selected, self.selected)
            && current.accepting_daa > observed
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl State {
    pub(super) fn append_locations(&self, bytes: &mut Vec<u8>) -> Result<()> {
        if self.rows.iter().all(|row| row.locations == Locations::default()) {
            return Ok(());
        }
        bytes.extend_from_slice(TAG);
        let count = u32::try_from(self.rows.len()).map_err(|_| invalid())?;
        count.serialize(bytes)?;
        for row in &self.rows {
            row.validate_locations()?;
            row.locations.serialize(bytes)?;
        }
        Ok(())
    }

    pub(super) fn load_locations(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let mut tail = bytes.strip_prefix(TAG).ok_or_else(invalid)?;
        if u32::deserialize_reader(&mut tail)? as usize != self.rows.len() || self.rows.len() > super::MAX_ROWS {
            return Err(invalid());
        }
        let mut any = false;
        for row in &mut self.rows {
            row.locations = Locations::deserialize_reader(&mut tail)?;
            any |= row.locations != Locations::default();
        }
        if !any || !tail.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }
}
