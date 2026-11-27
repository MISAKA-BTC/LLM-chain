//! Decode a caller-pinned EXEC threshold for a local comparison with the canonical Ticket.
pub use kaspa_consensus_core::palw_an1_input_binding_and_panel_court_v1::An1TargetThreshold257V1 as Threshold;

pub fn parse(raw: &str) -> Result<Threshold, String> {
    if raw.len() != 66 || !raw.is_ascii() {
        return Err("expected a 33-byte big-endian EXEC target in hex".into());
    }
    let (high, low) = raw.split_at(2);
    let low = low.parse::<kaspa_consensus_core::Hash>().map_err(|_| "invalid EXEC target hex")?.as_bytes();
    match high {
        "00" => Ok(Threshold::BelowTwoPow256(low)),
        "01" if low == [0; 32] => Ok(Threshold::MaxTwoPow256),
        _ => Err("EXEC target exceeds 2^256".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_target_is_strict_and_accepts_the_257_bit_endpoint() {
        let one = format!("00{}01", "00".repeat(31));
        let threshold = parse(&one).unwrap();
        let mut equal = [0; 32];
        equal[31] = 1;
        assert!(!threshold.admits_ticket_be(&equal));
        assert!(threshold.admits_ticket_be(&[0; 32]));
        assert!(!parse(&"00".repeat(33)).unwrap().admits_ticket_be(&[0; 32]));
        assert!(parse(&format!("01{}", "00".repeat(32))).unwrap().admits_ticket_be(&[255; 32]));
        assert!(parse(&format!("01{}", "01".repeat(32))).is_err());
        assert!(parse(&"00".repeat(32)).is_err());
    }
}
