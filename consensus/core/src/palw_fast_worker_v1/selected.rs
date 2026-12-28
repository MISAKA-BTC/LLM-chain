//! Keep resident projections local to one published tip, including negative
//! answers and failures. Callers must not perform any writes in these closures.
use super::{current, invalid};
use crate::{
    Hash64,
    api::ConsensusApi,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2},
};
use std::io;

pub(super) fn in_view<T>(native: &dyn ConsensusApi, tip: Hash64, epoch: u64, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    // The native node exposes a process-local publication counter. Older
    // single-state adapters still have their tip and import-epoch guards.
    let generation = native.palw_producer_read_generation_v1();
    current(native, tip, epoch)?;
    let result = read();
    current(native, tip, epoch)?;
    if generation != native.palw_producer_read_generation_v1() {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    result
}

pub(super) fn at_tip<T>(
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    read: impl FnOnce(&PalwChainStateV2, &PalwBlockContextV2) -> io::Result<T>,
) -> io::Result<T> {
    in_view(native, tip, epoch, || at_block(native, tip, tip, read))
}

/// Run inside in_view. A successful read of an absent row is distinct from
/// a missing callback. Only publish a row after the outer reader succeeds.
pub(super) fn at_block<T>(
    native: &dyn ConsensusApi,
    tip: Hash64,
    block: Hash64,
    read: impl FnOnce(&PalwChainStateV2, &PalwBlockContextV2) -> io::Result<T>,
) -> io::Result<T> {
    let mut once = Some(read);
    let mut result = None;
    native.palw_tb1_read_schedule_state(tip, block, &mut |state| {
        let projection = match (once.take(), state.last_point()) {
            (None, _) => Err(invalid("resident schedule reader repeated callback")),
            (_, None) => Err(io::ErrorKind::WouldBlock.into()),
            (_, Some(point)) if point.block != block => Err(invalid("resident schedule changed requested block")),
            (Some(read), Some(point)) => read(state, point),
        };
        // Propagate the original error on the normal path. Even an adapter
        // that swallows it cannot treat a failure as a valid empty answer.
        match projection {
            Ok(value) => {
                result = Some(Ok(value));
                Ok(())
            }
            Err(error) => {
                result = Some(Err(io::Error::from(error.kind())));
                Err(error)
            }
        }
    })?;
    result.ok_or(io::ErrorKind::WouldBlock)?
}

#[cfg(test)]
mod tests;
