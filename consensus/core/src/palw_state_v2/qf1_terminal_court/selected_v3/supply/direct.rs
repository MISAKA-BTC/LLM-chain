//! Direct opening receipts survive bulk evidence release. The initial
//! deposit has a native case of its own. A later replacement preserves
//! the earlier request instead and cannot be located from that case.
use super::*;
use crate::palw_state_v2::qf1_terminal_court::{CLOCKS, key as native_key, local_evidence_contract};
use crate::palw_tb1::panel_material::PublicOpening;
use crate::palw_tb1::winner_clock::Deadlines;

pub(super) fn visit(
    route: &Route,
    claim: Hash64,
    mut inspect: impl FnMut(&PanelMaterialCase, PublicOpening, MaterialPayment, Option<MaterialPayment>) -> io::Result<()>,
) -> io::Result<()> {
    let prefix = native_key(b'M', claim.as_byte_slice());
    let mut remaining = local_evidence_contract(route, claim)
        .filter(|(p, _)| p.valid())
        .map_or(0, |(p, _)| u64::from(p.concurrent_cases) * u64::from(p.openings_per_case));
    for ((_, k), raw) in route.aux.range((TABLE, prefix.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        if k.len() != 129 || raw.len() == 80 {
            continue;
        }
        let actor = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
        let case: PanelMaterialCase = borsh::from_slice(raw)?;
        let Some(position) = case.public_position(claim, actor) else { continue };
        remaining = remaining.checked_sub(1).ok_or_else(invalid)?;
        let scoped = |tag: &[u8]| [tag, claim.as_byte_slice(), actor.as_byte_slice()].concat();
        // Both a paid answer and an expired reservation retain their
        // request position. A direct deposit never creates this row.
        if let Some((block, daa)) = get::<(Hash64, u64)>(route, scoped(REQUEST_AT))? {
            if block != case.request || daa >= case.deadline {
                return Err(invalid());
            }
            continue;
        }
        let clock: Deadlines = get(route, public_key(CLOCKS, claim))?.ok_or_else(invalid)?;
        if case.pending
            || Some(case.deadline) != clock.hard_until.checked_add(1)
            || route.aux.contains_key(&(TABLE, scoped(REQUEST_SUPPLIER)))
            || route.aux.contains_key(&(TABLE, index(claim, actor)))
            || route.aux.contains_key(&(TABLE, public_key(OPENING_REPLY, actor)))
        {
            return Err(invalid());
        }
        let main = get(route, public_key(MATERIAL_PAYMENT, case.request))?.ok_or_else(invalid)?;
        let extra = get(route, public_key(REFERENCE_PAYMENT, case.request))?;
        debit(main)?;
        if let Some(reference) = extra {
            debit(reference)?;
            if reference.transaction == main.transaction || reference.input == main.input {
                return Err(invalid());
            }
        }
        inspect(&case, position, main, extra)?;
    }
    Ok(())
}

impl State {
    /// Reopen the one direct material payment named by each selected
    /// initial delivery. These independent expenses are not earnings.
    pub fn visit_gc2_direct_deposits_v3(
        &self,
        claim: Hash64,
        inspect: impl FnMut(&PanelMaterialCase, PublicOpening, MaterialPayment, Option<MaterialPayment>) -> io::Result<()>,
    ) -> io::Result<()> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        if !route.aux.contains_key(&(TABLE, key(CLAIM, claim))) {
            return Err(invalid());
        }
        visit(route, claim, inspect)
    }
}
