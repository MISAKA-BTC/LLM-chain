//! Explicit declaration for a new CCU reward source. These bytes identify a
//! claim only; native Final, Court, confirmation, fee and budget checks authorize
//! the amount. Old source markers and historical subsidy rules are unchanged.
use crate::Hash64;
use std::io;
pub const SOURCE_MARKER: &[u8; 8] = b"MNRISS02";
pub fn source_marker(claim: Hash64) -> Vec<u8> {
    [SOURCE_MARKER.as_slice(), claim.as_byte_slice()].concat()
}
pub fn source_claim_from_extra(extra: &[u8]) -> io::Result<Option<Hash64>> {
    if !extra.starts_with(SOURCE_MARKER) {
        return Ok(None);
    }
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "invalid minimal reward source marker");
    let (prefix, _) = crate::palw_exec_v2_anchor::palw_exec_v2_anchor_split(extra).map_err(|_| bad())?;
    let raw = prefix.strip_prefix(SOURCE_MARKER).ok_or_else(bad)?;
    let claim = Hash64::from_bytes(raw.try_into().map_err(|_| bad())?);
    if claim == Hash64::default() {
        return Err(bad());
    }
    Ok(Some(claim))
}
pub fn source_claim(payload: &[u8]) -> io::Result<Option<Hash64>> {
    let extra = crate::coinbase::coinbase_payload_extra_data(payload)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "truncated source coinbase"))?;
    source_claim_from_extra(extra)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_marker_has_one_exact_nonzero_claim_and_no_legacy_alias() {
        let claim = Hash64::from_u64_word(12);
        let encoded = source_marker(claim);
        assert_eq!(source_claim_from_extra(&encoded).unwrap(), Some(claim));
        for n in 8..encoded.len() {
            assert!(source_claim_from_extra(&encoded[..n]).is_err());
        }
        let mut extra = encoded;
        extra.push(0);
        assert!(source_claim_from_extra(&extra).is_err());
        assert!(source_claim_from_extra(&source_marker(Hash64::default())).is_err());
        assert_eq!(source_claim_from_extra(&crate::palw_state_v2::moe3_award::paid_devnet_source_marker(claim)).unwrap(), None);
    }
}
