//! Decode the public request independently of the Unix custody worker.
use kaspa_consensus_core::{Hash64, palw_qf1::TreeKind, palw_tb1::panel_material::PublicOpening};
use std::io;

/// The resident auditor requests one exact missing coordinate. Arbitrary batches,
/// supplied openings and a different Claim are never restored as this purpose.
pub fn requested_coordinate(payload: &[u8], claim: Hash64) -> io::Result<PublicOpening> {
    use kaspa_consensus_core::palw_tb1::panel_material::PUBLIC_END_REQUEST_TAG;
    let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
    let p = payload.strip_prefix(PUBLIC_END_REQUEST_TAG).ok_or_else(|| invalid("not a public opening request"))?;
    if p.len() != 75 || p[..64] != claim.as_bytes() || p[64] != 0x82 || p[65] != 1 {
        return Err(invalid("objective acquisition changes its single retained coordinate"));
    }
    let index = u64::from_be_bytes(p[67..75].try_into().expect("checked coordinate width"));
    let (tree, index, tile) = match p[66] {
        1 => (TreeKind::Input, index, None),
        2 => (TreeKind::Answer, index, None),
        3 => (TreeKind::Readout, index, None),
        4 => (TreeKind::Trace, index, None),
        5 => (TreeKind::Trace, index >> 32, Some(index as u32)),
        _ => return Err(invalid("unknown public tree")),
    };
    Ok(PublicOpening { tree, index, tile })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acquisition_restores_exact_claim_and_nested_coordinate_only() {
        let claim = Hash64::from_u64_word(7);
        for q in [
            PublicOpening { tree: TreeKind::Answer, index: 5, tile: None },
            PublicOpening { tree: TreeKind::Trace, index: 9, tile: Some(70) },
        ] {
            let bytes = PublicOpening::retained_batch(claim, &[q]).unwrap();
            assert_eq!(requested_coordinate(&bytes, claim).unwrap(), q);
            assert!(requested_coordinate(&bytes, Hash64::from_u64_word(8)).is_err());
            let mut truncated = bytes.clone();
            truncated.pop();
            assert!(requested_coordinate(&truncated, claim).is_err());
            let supplied = q.supplied_packet(claim, &[0, 1, 9]).unwrap();
            assert!(requested_coordinate(&supplied, claim).is_err());
        }
        let batch = PublicOpening::retained_batch(
            claim,
            &[
                PublicOpening { tree: TreeKind::Answer, index: 5, tile: None },
                PublicOpening { tree: TreeKind::Answer, index: 6, tile: None },
            ],
        )
        .unwrap();
        assert!(requested_coordinate(&batch, claim).is_err());
    }
}
