//! Retain the first valid public freeze vote per peer before a quorum exists.
//! These records grant no local signing authority. The normal caller checks the
//! selected preparation and vote lock before this read, and revalidates the
//! assembled packet and import view before pinning a funded quorum.
use super::{super::funding::bounded_packet, Hash64, Path, io, ml_dsa_87, retain_once};
use kaspa_consensus_core::{
    palw_tb1::short_freeze::VOTE_BYTES, palw_unified_carrier_and_eligibility_v1::schedule::valid_schedule_vote,
};

type Rows = [Option<Vec<u8>>; 4];
type Keys = [ml_dsa_87::MLDSA87VerificationKey; 4];

// A previously funded freeze or release must use exactly its original set,
// even when additional honest seats have since joined.
pub(super) fn quorum(dir: &Path, token: Hash64, max_row: usize) -> io::Result<Option<Rows>> {
    // Borsh option tag, vector length, and the bounded row for each seat.
    let cap = 4 * (max_row + 5);
    bounded_packet(&dir.join(format!("quorum-{token}")), cap)?.map(|raw| borsh::from_slice(&raw)).transpose()
}

pub(super) fn freeze_rows(dir: &Path, freeze: Hash64, local: usize, keys: &Keys, received: &Rows) -> io::Result<Rows> {
    if let Some(pinned) = quorum(dir, freeze, VOTE_BYTES)? {
        return Ok(pinned);
    }
    let mut rows = received.clone();
    for (sender, row) in rows.iter_mut().enumerate() {
        if sender == local {
            // Only the existing vote lock can provide our own row.
            continue;
        }
        let name = format!("peer-vote-{freeze}-{sender}");
        if let Some(prior) = bounded_packet(&dir.join(&name), VOTE_BYTES)? {
            if !valid_schedule_vote(keys, freeze, sender, &prior) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "retained SCHEDULE vote differs from its freeze or seat"));
            }
            *row = Some(prior);
        } else if let Some(bytes) = row {
            if valid_schedule_vote(keys, freeze, sender, bytes) {
                retain_once(dir, &name, bytes)?;
            } else {
                *row = None;
            }
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::{SCHEDULE_FREEZE_DOMAIN, schedule_freeze_packet};

    fn fixture(freeze: Hash64) -> (Keys, Rows) {
        let pairs = [1, 2, 3, 4].map(|seed| ml_dsa_87::generate_key_pair([seed; 32]));
        let keys =
            pairs.each_ref().map(|pair| ml_dsa_87::MLDSA87VerificationKey::new(pair.verification_key.as_slice().try_into().unwrap()));
        let rows = std::array::from_fn(|seat| {
            let signature =
                ml_dsa_87::sign(&pairs[seat].signing_key, freeze.as_byte_slice(), SCHEDULE_FREEZE_DOMAIN, [0; 32]).unwrap();
            Some([[seat as u8].as_slice(), signature.as_slice()].concat())
        });
        (keys, rows)
    }

    #[test]
    fn two_nonoverlapping_peer_visits_can_finish_the_same_freeze_after_restart() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let freeze = Hash64::from_bytes([7; 64]);
        let (keys, votes) = fixture(freeze);
        let first = [None, votes[1].clone(), None, votes[3].clone()];
        let rows = freeze_rows(dir, freeze, 3, &keys, &first).unwrap();
        assert_eq!(rows, first);
        assert!(schedule_freeze_packet(&keys, freeze, rows.each_ref().map(Option::as_deref)).is_none());
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
        // After restart only our own lock and a *different* peer are live.
        let second = [None, None, votes[2].clone(), votes[3].clone()];
        let rows = freeze_rows(dir, freeze, 3, &keys, &second).unwrap();
        assert_eq!(rows[1], votes[1]);
        let packet = schedule_freeze_packet(&keys, freeze, rows.each_ref().map(Option::as_deref)).unwrap();
        retain_once(dir, &format!("quorum-{freeze}"), &borsh::to_vec(&rows).unwrap()).unwrap();
        let resumed = freeze_rows(dir, freeze, 3, &keys, &votes).unwrap();
        assert_eq!(resumed, rows);
        assert_eq!(schedule_freeze_packet(&keys, freeze, resumed.each_ref().map(Option::as_deref)).unwrap(), packet);
        assert_ne!(schedule_freeze_packet(&keys, freeze, votes.each_ref().map(Option::as_deref)).unwrap(), packet);
    }

    #[test]
    fn partial_freeze_rechecks_id_seat_roster_and_read_bounds() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let freeze = Hash64::from_bytes([8; 64]);
        let (mut keys, votes) = fixture(freeze);
        let input = [votes[1].clone(), votes[1].clone(), None, votes[3].clone()];
        let rows = freeze_rows(dir, freeze, 3, &keys, &input).unwrap();
        assert!(rows[0].is_none());
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
        let empty: Rows = Default::default();
        let other = Hash64::from_bytes([9; 64]);
        assert_eq!(freeze_rows(dir, other, 3, &keys, &input).unwrap()[1], None);
        assert_eq!(freeze_rows(dir, other, 3, &keys, &empty).unwrap(), empty);
        keys.swap(1, 2);
        assert_eq!(freeze_rows(dir, freeze, 3, &keys, &empty).unwrap_err().kind(), io::ErrorKind::InvalidData);
        keys.swap(1, 2);
        let path = dir.join(format!("peer-vote-{freeze}-1"));
        for size in [VOTE_BYTES - 1, VOTE_BYTES + 1] {
            std::fs::write(&path, vec![0u8; size]).unwrap();
            assert_eq!(freeze_rows(dir, freeze, 3, &keys, &input).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }
}
