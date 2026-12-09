//! A new-cycle PANEL close carries the original provider's exact signed packet.
//! The outer tag is distinct; no legacy mining-round bytes are synthesized.
use crate::Hash64;
use std::io;
pub const TAG: &[u8; 8] = b"TB1FPN01";
pub const MAX_BYTES: usize = 16_384;
pub struct FastPanelCarrierV1<'a> {
    pub lease: Hash64,
    pub cycle_sequence: u64,
    pub provider_packet: &'a [u8],
}
impl<'a> FastPanelCarrierV1<'a> {
    pub fn decode(payload: &'a [u8]) -> io::Result<Self> {
        if !(80..=MAX_BYTES).contains(&payload.len()) || !payload.starts_with(TAG) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid bounded fast PANEL carrier"));
        }
        let lease = Hash64::from_bytes(payload[8..72].try_into().expect("fixed lease"));
        let cycle_sequence = u64::from_le_bytes(payload[72..80].try_into().expect("fixed sequence"));
        let provider_packet = &payload[80..];
        if lease == Hash64::default() || !provider_packet.starts_with(crate::palw_tb1::panel_policy::PANEL_CLOSE_TAG) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "fast PANEL omitted the exact signed provider packet"));
        }
        Ok(Self { lease, cycle_sequence, provider_packet })
    }
    pub fn encode(lease: Hash64, cycle_sequence: u64, provider_packet: &[u8]) -> io::Result<Vec<u8>> {
        let payload = [TAG.as_slice(), lease.as_byte_slice(), &cycle_sequence.to_le_bytes(), provider_packet].concat();
        FastPanelCarrierV1::decode(&payload)?;
        Ok(payload)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_panel_wire_cannot_alias_legacy_or_another_cycle() {
        let legacy = [crate::palw_tb1::panel_policy::PANEL_CLOSE_TAG.as_slice(), &[7; 64]].concat();
        let bytes = FastPanelCarrierV1::encode(Hash64::from_u64_word(1), 9, &legacy).unwrap();
        let read = FastPanelCarrierV1::decode(&bytes).unwrap();
        assert_eq!(read.provider_packet, legacy);
        assert_eq!(read.cycle_sequence, 9);
        assert!(FastPanelCarrierV1::decode(&legacy).is_err());
        let mut missing = bytes.clone();
        missing[80] = 0;
        assert!(FastPanelCarrierV1::decode(&missing).is_err());
        let mut oversized = bytes;
        oversized.resize(MAX_BYTES + 1, 0);
        assert!(FastPanelCarrierV1::decode(&oversized).is_err());
    }
}
