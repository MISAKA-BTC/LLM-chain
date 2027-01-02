//! Release only after the signed horizon, native adjudication and same-fold fault observation.
use super::*;
pub(super) fn due_key(scope: Hash64, at: u64) -> Vec<u8> {
    [DUE, &at.to_be_bytes(), scope.as_byte_slice()].concat()
}
pub(super) fn schedule(b: &mut TransitionBuilder<'_>, scope: Hash64, at: u64) -> Result<(), PalwStateV2Error> {
    b.write_kernel_row_encoded_v1(TABLE, &due_key(scope, at), Some(&()))?;
    b.write_kernel_row_encoded_v1(TABLE, &key(DUE_AT, scope), Some(&at))
}

impl PalwChainStateV2 {
    pub(in crate::palw_state_v2) fn gc2_panel_fault_holds(&self, claim: Hash64) -> Result<bool, PalwStateV2Error> {
        let Some(manifest) = self.gc2_protocol_manifest().map_err(|_| refusal())? else {
            return Ok(false);
        };
        if manifest.version != 2 {
            return Ok(false);
        }
        let Some(source) = self.gc2_original_source(claim).map_err(|_| refusal())? else {
            return Ok(false);
        };
        let route = self.kernel_route.as_ref().ok_or_else(refusal)?;
        if evidence::archived(route, claim).map_err(|_| refusal())? {
            return Ok(false);
        }
        let fault = self.gc2_consensus_fault_receipt(source.work.protocol_profile).map_err(|_| refusal())?;
        // The profile's first permanent receipt is scoped to a particular work.
        // Other certified refutations can follow and retain their own positions.
        Ok(fault.is_some_and(|r| r.work() == source.subject.work_key)
            || (self.qf1_first_refutation(claim).is_some()
                && self.gc2_selected_certification_receipt(source.subject.work_key).map_err(|_| refusal())?.is_some()))
    }
}

pub(in crate::palw_state_v2) fn sweep_one(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    now: u64,
) -> Result<(), PalwStateV2Error> {
    let Some(route) = &b.state.kernel_route else {
        return Ok(());
    };
    let Some(((_, due), raw)) =
        route.aux.range((TABLE, DUE.to_vec())..).next().filter(|((table, k), _)| *table == TABLE && k.starts_with(DUE))
    else {
        return Ok(());
    };
    let suffix = due.strip_prefix(DUE).filter(|s| s.len() == 72).ok_or_else(refusal)?;
    let at = u64::from_be_bytes(suffix[..8].try_into().map_err(|_| refusal())?);
    if at > now {
        return Ok(());
    }
    let scope = Hash64::from_bytes(suffix[8..].try_into().map_err(|_| refusal())?);
    let due = due.clone();
    if !raw.is_empty() || route.aux.get(&(TABLE, key(DUE_AT, scope))).and_then(|r| borsh::from_slice::<u64>(r).ok()) != Some(at) {
        return Err(refusal());
    }
    let manifest = b.state.gc2_protocol_manifest().map_err(|_| refusal())?.filter(|m| m.version == 2).ok_or_else(refusal)?;
    let pool: Option<PoolBookingV2> =
        route.aux.get(&(TABLE, key(POOL, scope))).map(|r| borsh::from_slice(r)).transpose().map_err(|_| refusal())?;
    let mut original = None;
    let mut held = false;
    if let Some(book) = pool {
        if book.retention_until >= now {
            return Err(refusal());
        }
        let claim = b.state.qf1_original_for_slot(book.close.block, book.exec_slot).map_err(|_| refusal())?;
        if let Some((id, _)) = claim {
            let source = b.state.gc2_original_source(id).map_err(|_| refusal())?.ok_or_else(refusal)?;
            if source.reservation != book.reservation || source.work.protocol_profile != book.protocol_profile {
                return Err(refusal());
            }
            original = Some(id);
            held = b.state.gc2_panel_fault_holds(id)?
                || b.state.qf1_unresolved_post_final_duty_checked(id)?
                || b.state.winner_material_retained(id, now)?
                || b.state.qf1_hard_end(id).is_none_or(|end| now < end)
                || b.state.qf1_retention_end(id).is_none_or(|end| now < end);
        } else {
            // Even if the certificate index is unavailable, an intake row at this
            // exact slot cannot be used as evidence that no obligation exists.
            let prefix = [b"I".as_slice(), book.close.block.as_byte_slice(), &book.exec_slot.to_be_bytes()].concat();
            if route.aux.range((TABLE, prefix.clone())..).next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
                return Err(refusal());
            }
        }
    }
    let max = manifest.certification.max_population;
    booking::visit_route(parent.kernel_route.as_ref().ok_or_else(refusal)?, scope, max, |_, opening, _| {
        if opening.packet.terms.retention_until_daa >= now {
            return Err(invalid("P2 signed retention has not elapsed"));
        }
        held |= super::super::bmr1::panel_v2::under_review(&b.state, opening.packet.terms.model);
        Ok(())
    })
    .map_err(|_| refusal())?;
    if let Some(book) = pool {
        held = super::super::qf1_terminal_court::selected_v3::protect_or_archive(b, parent, book, held)?;
    }
    if held {
        let Some(next) = now.checked_add(1) else {
            return Ok(());
        };
        b.write_kernel_row(TABLE, due, None)?;
        return schedule(b, scope, next);
    }
    booking::visit_route(parent.kernel_route.as_ref().ok_or_else(refusal)?, scope, max, |id, opening, _| {
        if pool.is_some() {
            let k = member_key(MEMBER, scope, id);
            let member = b
                .state
                .kernel_route
                .as_ref()
                .and_then(|r| r.aux.get(&(TABLE, k.clone())))
                .ok_or_else(|| invalid("P2 closeout lacks booked member"))
                .and_then(|raw| borsh::from_slice::<MemberBookingV2>(raw))?;
            super::super::bmr1::panel_v2::release_member(b, scope, &opening.packet.terms, member, original).map_err(state_error)?;
            b.write_kernel_row(TABLE, k, None).map_err(state_error)?;
        }
        evidence::maybe_prune(b, original, id).map_err(state_error)?;
        b.write_kernel_row(TABLE, member_key(ENROLLMENT, scope, id), None).map_err(state_error)
    })
    .map_err(|e| {
        if e.kind() == io::ErrorKind::WouldBlock {
            PalwStateV2Error::NativeContextUnavailable(
                crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
            )
        } else {
            refusal()
        }
    })?;
    evidence::close_union(b, original)?;
    if pool.is_some() {
        b.write_kernel_row(TABLE, key(POOL, scope), None)?;
    }
    b.write_kernel_row(TABLE, key(COUNT, scope), None)?;
    b.write_kernel_row(TABLE, key(DUE_AT, scope), None)?;
    b.write_kernel_row(TABLE, due, None)
}
