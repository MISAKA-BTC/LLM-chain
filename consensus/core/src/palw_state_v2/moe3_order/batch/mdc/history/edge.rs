//! Verify the same opening on redo and undo. The parent root is only
//! reconstructed at the crossing. Later edges use the pinned child anchor,
//! original clock and the bounded set of changes in this block.
use super::*;

pub(in crate::palw_state_v2) fn check_parent(parent: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Checked<()> {
    let Some(book) = selected_pin(parent)? else { return Ok(()) };
    let at = book.profile.activation_daa;
    let Some(prev) = parent.last_point() else {
        return if delta.point.daa_score >= at { Err(BAD) } else { Ok(()) };
    };
    if prev.daa_score > delta.point.daa_score {
        return Err(BAD);
    }
    if prev.daa_score >= at {
        check_contract(parent, book)?;
        return book.check_selected_clock(parent, route(parent)?);
    }
    if delta.point.daa_score >= at {
        check_adoption_parent(parent, at)?;
    }
    Ok(())
}

// The GC2 reader authenticates the stored P2 row against its Court v4,
// including the network, selected parent, approved history and exact book.
// Neither the presence of a clock nor Court alone may activate the budget.
pub(super) fn check_contract(state: &PalwChainStateV2, book: &Book) -> Checked<()> {
    if state.last_point().is_some_and(|tip| tip.daa_score >= book.profile.activation_daa)
        && !super::super::super::seller::selected(state, book.profile)?
    {
        return Err(BAD);
    }
    Ok(())
}

pub(in crate::palw_state_v2::moe3_order::batch::mdc) fn check_child(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Checked<()> {
    let Some(book) = selected_pin(state)? else { return Ok(()) };
    let r = route(state)?;
    if point.daa_score < book.profile.activation_daa {
        return check_pre_cut(r);
    }
    if state.last_point() != Some(&point) {
        return Err(BAD);
    }
    check_contract(state, book)?;
    let carrier = state.selected_rate_clock_ms().map_err(|_| BAD)?.ok_or(BAD)?;
    let now = book.checked_clock(r)?;
    check_clock(book, point, carrier, now, entries)?;
    rolling::credits::check_edge(r, book.profile, point.daa_score, now, entries)?;
    // The exact open-left windows include old payments even in a block
    // with no new award. Expiry only releases unpaid predecessor debt.
    let current = View::from(&rolling::load(r, book.trial, now)?.1);
    book.view(r, now, current)?;
    Ok(())
}

pub(super) fn check_clock(book: &Book, point: PalwBlockContextV2, carrier: u64, now: u64, entries: &[PalwDeltaEntryV2]) -> Checked<()> {
    let origin = book.opening.cut_ms;
    let current = origin.checked_add(now).ok_or(BAD)?;
    let mut parent = None;
    let mut opening = false;
    let mut tick = None;
    for entry in entries {
        match entry {
            PalwDeltaEntryV2::LastPoint { old, new } => {
                if parent.is_some() || *new != Some(point) {
                    return Err(BAD);
                }
                parent = Some(old.ok_or(BAD)?);
            }
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if key.as_slice() == CUT => {
                let anchor: Anchor = borsh::from_slice(new.as_deref().ok_or(BAD)?).map_err(|_| BAD)?;
                if opening || old.is_some() || anchor != book.anchor() {
                    return Err(BAD);
                }
                opening = true;
            }
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if key.as_slice() == CLOCK => {
                let updated: Clock = borsh::from_slice(new.as_deref().ok_or(BAD)?).map_err(|_| BAD)?;
                if tick.is_some() || updated != (origin, current, book.profile) {
                    return Err(BAD);
                }
                tick = Some(old.as_deref());
            }
            _ => {}
        }
    }
    let prior = parent.ok_or(BAD)?;
    if prior.daa_score > point.daa_score || opening != (prior.daa_score < book.profile.activation_daa) {
        return Err(BAD);
    }
    if opening {
        if prior.block != book.parent || tick != Some(None) || now != 0 || carrier != origin {
            return Err(BAD);
        }
        return Ok(());
    }
    // Identical kernel writes are omitted from the native journal.
    let previous = match tick {
        None => current,
        Some(None) => return Err(BAD),
        Some(Some(raw)) => {
            let (start, previous, profile): Clock = borsh::from_slice(raw).map_err(|_| BAD)?;
            if start != origin || previous < origin || previous >= current || profile != book.profile {
                return Err(BAD);
            }
            previous
        }
    };
    if current != carrier.min(previous.saturating_add(book.profile.max_step_ms)) {
        return Err(BAD);
    }
    Ok(())
}
