//! Local holder packet storage, separate from network Court stock and
//! remote copies. No reclaim from an unsigned forecast or under a Job lock.
use super::*;
use kaspa_consensus_core::{mldsa87_primitives::MLDSA87_SIGNATURE_LEN, palw_fast_final600::offer::MAX_PAYLOAD_BYTES};
use kaspa_utils::storage_budget::{self, LocalVolumeHold, StorageCategory, StorageReservation};

type Hold = (Option<StorageReservation>, Option<LocalVolumeHold>);

fn wait(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, format!("resident Job storage unavailable: {error}"))
}

// Every retained record is published separately. This byte lower bound
// does not guarantee filesystem metadata, compression or block rounding.
// Existing packets and abandoned writes are already in the free sample.
fn need(message: usize, staged: Option<usize>) -> io::Result<u64> {
    let payload = message.checked_add(3 * MLDSA87_SIGNATURE_LEN).filter(|n| *n <= MAX_PAYLOAD_BYTES).ok_or_else(uncertain)?;
    let mut bytes = u64::try_from(payload).map_err(wait)?.checked_add(2 * 64).ok_or_else(uncertain)?;
    if let Some(length) = staged {
        // Scratch + intent and the unsigned marker. Include the unsigned
        // marker and signing marker together during the no-clobber turn.
        bytes = u64::try_from(length)
            .map_err(wait)?
            .checked_mul(2)
            .and_then(|n| n.checked_add(64))
            .and_then(|n| n.checked_add(bytes))
            .ok_or_else(uncertain)?;
    }
    Ok(bytes)
}

fn hold(root: &Path, bytes: u64) -> io::Result<Hold> {
    if let Some(budget) = storage_budget::global() {
        // Holder administration data, not a Court release or GC target.
        // reserve_global may invoke reclamation; this path must not.
        let token = budget.reserve(StorageCategory::Other, bytes).map_err(wait)?;
        token.check_fresh_allocation(root).map_err(wait)?;
        Ok((Some(token), None))
    } else {
        Ok((None, Some(LocalVolumeHold::acquire(root, bytes, Default::default()).map_err(wait)?)))
    }
}

pub(super) fn preview(root: &Path, trial: &Trial) -> io::Result<()> {
    let bytes = need(trial.offer.message()?.len(), Some(borsh::to_vec(trial)?.len()))?;
    hold(root, bytes).map(drop)
}

pub(in crate::palw_tb1_holder::successor_exchange) fn signing(root: &Path, message: usize) -> io::Result<Hold> {
    hold(root, need(message, None)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsigned_capacity_precedes_the_marker_and_reopened_packets_need_no_second_intent() {
        let message = MAX_PAYLOAD_BYTES - 3 * MLDSA87_SIGNATURE_LEN;
        assert_eq!(need(message, None).unwrap(), MAX_PAYLOAD_BYTES as u64 + 128);
        assert_eq!(need(message, Some(200)).unwrap() - need(message, None).unwrap(), 464);
        assert!(need(message + 1, None).is_err());
        assert!(need(usize::MAX, None).is_err());
        #[cfg(target_pointer_width = "64")]
        assert!(need(message, Some(usize::MAX)).is_err());
    }
}
