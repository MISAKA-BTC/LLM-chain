//! Both undo and redo expose the child when the clearing receipt and its
//! source height are present. Verify touched rows only, never replay the book.
use super::*;

const BAD: PalwStateV2Error = DeltaMismatch("MDC pending delta does not match selected clearing");

pub(in crate::palw_state_v2) fn check(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    super::super::checkpoint::check_replay(state, point, entries)?;
    history::edge::check_child(state, point, entries)?;
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        let Some(suffix) = key.strip_prefix(PENDING) else { continue };
        let r = route(state)?;
        let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or(BAD)?;
        let trial = profile.mdc.ok_or(BAD)?;
        let (raw, opening) = match (old, new) {
            (None, Some(bytes)) => (bytes, true),
            (Some(bytes), None) => (bytes, false),
            _ => return Err(BAD),
        };
        let (origin, id, amount): Waiting = borsh::from_slice(raw).map_err(|_| BAD)?;
        if suffix != id.as_byte_slice()
            || origin < profile.activation_daa
            || (opening && origin != point.daa_score)
            || (!opening && point.daa_score.checked_sub(origin).is_none_or(|age| age < trial.maturity_daa))
            || (profile.listing.is_some() && r.aux_row::<u64>(TABLE, &index(venue::HEIGHT, id)) != Some(origin))
        {
            return Err(BAD);
        }
        posted(r, id, amount)?;
        if opening {
            let receipt: Receipt = r.aux_row(TABLE, &index(CLOSE, id)).ok_or(BAD)?;
            if receipt.0.0 != point.block {
                return Err(BAD);
            }
        }
    }
    Ok(())
}
