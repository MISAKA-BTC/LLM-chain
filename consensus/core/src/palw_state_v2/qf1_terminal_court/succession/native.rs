//! Append one selected event per row change. The authority index prevents
//! a parallel legacy authorization from claiming the same predecessor.
use super::*;
use crate::palw_state_v2::bmr1::{
    self,
    common_tb1::{self, CommonServiceDuty},
};
use crate::palw_tb1::{common_rebootstrap::CommonRecoveryReceipt, common_role::handover::authorization};
use std::collections::BTreeSet;
pub(in crate::palw_state_v2::qf1_terminal_court) const SLOT: &[u8; 8] = b"TB1SUI01";

fn body(raw: &[u8]) -> io::Result<&[u8]> {
    ensure((5..=MAX_ROW + 4).contains(&raw.len()))?;
    let (count, bytes) = raw.split_at(4);
    ensure(count == u32::try_from(bytes.len()).map_err(|_| invalid())?.to_le_bytes())?;
    Ok(bytes)
}

fn id(key: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(key.get(8..).ok_or_else(invalid)?.try_into().map_err(|_| invalid())?))
}

pub(super) fn decode(raw: &[u8], key: Hash64) -> io::Result<SelectedSuccession> {
    let mut bytes = body(raw)?;
    let origin = Origin::deserialize(&mut bytes)?;
    ensure(origin.contract.transition.key() == key && origin.budget.demand.0[5] >= raw.len() as u64)?;
    let mut selected = SelectedSuccession::new(origin)?;
    while !bytes.is_empty() {
        selected.apply(Event::deserialize(&mut bytes)?)?;
    }
    Ok(selected)
}

impl PalwChainStateV2 {
    fn succession_bytes(&self, key: Hash64) -> Option<&[u8]> {
        self.kernel_route_state_v1()?.aux.get(&(TABLE, public_key(ROW, key))).map(|v| v.as_slice())
    }
    pub fn tb1_succession(&self, t: Transition) -> io::Result<Option<SelectedSuccession>> {
        let Some(raw) = self.succession_bytes(t.key()) else { return Ok(None) };
        let selected = decode(raw, t.key())?;
        ensure(selected.contract().transition == t)?;
        linked(self.kernel_route_state_v1().ok_or_else(invalid)?, &selected)?;
        Ok(Some(selected))
    }
    pub(in crate::palw_state_v2) fn tb1_succession_claimed(&self, authority: Hash64) -> bool {
        self.kernel_route_state_v1().is_some_and(|r| r.aux.contains_key(&(TABLE, public_key(SLOT, authority))))
    }
}

fn linked(route: &PalwKernelRouteStateV1, selected: &SelectedSuccession) -> io::Result<()> {
    let c = selected.contract();
    let genesis = if let Some(first) = super::super::direct::selected(route)? {
        first.genesis
    } else {
        let initial: CommonRecoveryReceipt = route.aux_row(TABLE, super::super::COMMON_RECOVERY_KEY).ok_or_else(invalid)?;
        initial.terms.genesis
    };
    ensure(
        genesis == c.transition.genesis
            && route.aux_row(TABLE, &public_key(authorization::AUTHORITY, c.transition.predecessor)) == Some(c.authority)
            && route.aux_row(TABLE, &public_key(SLOT, c.authority)) == Some(c.transition.key())
            && !route.aux.contains_key(&(TABLE, public_key(authorization::SUCCESSOR, c.authority))),
    )?;
    let check = |start: &Start| -> io::Result<()> {
        let expected = selected.duty(start)?;
        let k = public_key(common_tb1::ASSIGNMENT, start.assignment);
        if let Some(raw) = route.aux.get(&(TABLE, k)) {
            ensure(borsh::from_slice::<CommonServiceDuty>(raw)? == expected)?;
        }
        Ok(())
    };
    match &selected.record.state {
        State::Pending => Ok(()),
        State::Started(s) | State::Recovering(s) | State::Preparing(s, _) | State::Expired(s, _) => check(s),
        State::Returned(r, _, s) => {
            check(r)?;
            check(s)
        }
    }
}

pub(in crate::palw_state_v2::qf1_terminal_court) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> io::Result<()> {
    for prefix in [ROW, SLOT] {
        for ((_, key), raw) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(prefix))
        {
            if prefix == ROW {
                linked(route, &decode(raw, id(key)?)?)?;
            } else {
                let hash = borsh::from_slice::<Hash64>(raw)?;
                let row = route.aux.get(&(TABLE, public_key(ROW, hash))).ok_or_else(invalid)?;
                let origin = Origin::deserialize(&mut body(row)?)?;
                ensure(origin.contract.authority == id(key)? && origin.contract.transition.key() == hash)?;
            }
        }
    }
    Ok(())
}

impl SelectedSuccession {
    fn duty(&self, start: &Start) -> io::Result<CommonServiceDuty> {
        let purpose = match start.route {
            Route::Independent => Purpose::Independent,
            Route::ReturnToService => Purpose::Return,
            _ => Purpose::Ordinary,
        };
        let terms = self.terms(purpose)?;
        Ok(CommonServiceDuty {
            seats: start.seats.map(|r| (r.seat.operator, r.seat.bond)),
            service_until_exclusive: terms.service_until_exclusive,
            evidence_until_exclusive: terms.evidence_until_exclusive,
            exposure_sompi: terms.exposure_sompi,
        })
    }
}

/// Created exclusively by admission on the selected parent. No wire constructor.
#[derive(Clone)]
pub struct CheckedSuccession {
    transition: Transition,
    authority: Hash64,
    edge: Edge,
    old: Option<Vec<u8>>,
    next: Vec<u8>,
    bind: Option<(Hash64, CommonServiceDuty)>,
}
impl CheckedSuccession {
    pub(super) fn open_origin(state: &PalwChainStateV2, origin: Origin) -> io::Result<Self> {
        let transition = origin.contract.transition;
        let authority = origin.contract.authority;
        ensure(
            state.succession_bytes(transition.key()).is_none()
                && !state.tb1_succession_claimed(authority)
                && state.tb1_cohort_authority(transition.predecessor)? == Some(authority)
                && state.tb1_cohort_successor(authority)?.is_none(),
        )?;
        let next = borsh::to_vec(&origin)?;
        let selected = SelectedSuccession::new(origin)?;
        ensure(next.len() <= MAX_ROW && (next.len() + 4) as u64 <= selected.origin.budget.demand.0[5])?;
        Ok(Self { transition, authority, edge: selected.last, old: None, next, bind: None })
    }
    pub(super) fn append(state: &PalwChainStateV2, t: Transition, event: Event) -> io::Result<Self> {
        let mut selected = state.tb1_succession(t)?.ok_or_else(invalid)?;
        let old = state.succession_bytes(t.key()).ok_or_else(invalid)?;
        let mut next = body(old)?.to_vec();
        event.serialize(&mut next)?;
        ensure(next.len() <= MAX_ROW && (next.len() + 4) as u64 <= selected.origin.budget.demand.0[5])?;
        let bind = match &event.action {
            Action::Start(s) => Some((s.assignment, selected.duty(s)?)),
            _ => None,
        };
        selected.apply(event)?;
        Ok(Self { transition: t, authority: selected.contract().authority, edge: selected.last, old: Some(old.to_vec()), next, bind })
    }
    pub(in crate::palw_state_v2) fn apply(
        self,
        builder: &mut TransitionBuilder<'_>,
        parent: Option<Hash64>,
        point: &PalwBlockContextV2,
    ) -> Result<(), PalwStateV2Error> {
        let err = || PalwStateV2Error::DeltaMismatch("stale TB1 succession parent or authority");
        let state = &builder.state;
        let key = self.transition.key();
        if parent != Some(self.edge.parent)
            || !at(self.edge, point)
            || state.succession_bytes(key) != self.old.as_deref()
            || state.tb1_cohort_authority(self.transition.predecessor).map_err(|_| err())? != Some(self.authority)
            || state.tb1_cohort_successor(self.authority).map_err(|_| err())?.is_some()
            || state.tb1_succession_claimed(self.authority) != self.old.is_some()
        {
            return Err(err());
        }
        if self.old.is_none() {
            builder.write_kernel_row_encoded_v1(TABLE, &public_key(SLOT, self.authority), Some(&key))?;
        }
        if let Some((id, duty)) = self.bind {
            common_tb1::bind(
                builder,
                point,
                id,
                &duty.seats,
                duty.service_until_exclusive,
                duty.evidence_until_exclusive,
                duty.exposure_sompi,
            )?;
        }
        builder.write_kernel_row_encoded_v1(TABLE, &public_key(ROW, key), Some(&self.next))
    }
}

fn at(edge: Edge, point: &PalwBlockContextV2) -> bool {
    edge.child.block == point.block && edge.child.at.daa == point.daa_score && edge.child.at.blue == point.blue_score
}

pub(in crate::palw_state_v2) fn check_delta(
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    entries: &[PalwDeltaEntryV2],
) -> Result<(), PalwStateV2Error> {
    check(state, &point, entries).map_err(|_| PalwStateV2Error::DeltaMismatch("inconsistent TB1 succession delta"))
}

fn check(state: &PalwChainStateV2, point: &PalwBlockContextV2, entries: &[PalwDeltaEntryV2]) -> io::Result<()> {
    let mut slots = BTreeSet::new();
    let mut opened = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for entry in entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
        if key.starts_with(SLOT) {
            let hash = borsh::from_slice::<Hash64>(new.as_deref().ok_or_else(invalid)?)?;
            ensure(old.is_none() && slots.insert((id(key)?, hash)))?;
        } else if key.starts_with(ROW) {
            let hash = id(key)?;
            let raw = new.as_deref().ok_or_else(invalid)?;
            ensure(seen.insert(hash) && state.succession_bytes(hash) == Some(raw))?;
            let selected = if let Some(prior) = old {
                let mut selected = decode(prior, hash)?;
                let suffix = body(raw)?.strip_prefix(body(prior)?).ok_or_else(invalid)?;
                let event = borsh::from_slice::<Event>(suffix)?;
                let start = match &event.action {
                    Action::Start(s) => Some(**s),
                    _ => None,
                };
                selected.apply(event)?;
                if let Some(start) = start {
                    check_binding(state, entries, &selected, &start)?;
                }
                selected
            } else {
                let origin = borsh::from_slice::<Origin>(body(raw)?)?;
                ensure(origin.contract.transition.key() == hash && opened.insert((origin.contract.authority, hash)))?;
                SelectedSuccession::new(origin)?
            };
            ensure(at(selected.last, point) && raw.len() as u64 <= selected.origin.budget.demand.0[5])?;
            linked(state.kernel_route_state_v1().ok_or_else(invalid)?, &selected)?;
        } else if key.starts_with(authorization::SUCCESSOR) {
            ensure(!state.tb1_succession_claimed(id(key)?))?;
        }
    }
    ensure(slots == opened)
}

fn check_binding(
    state: &PalwChainStateV2,
    entries: &[PalwDeltaEntryV2],
    selected: &SelectedSuccession,
    start: &Start,
) -> io::Result<()> {
    let duty = selected.duty(start)?;
    let assignment = start.assignment;
    let inserted = |k: Vec<u8>| -> io::Result<()> {
        let raw = state.kernel_route_state_v1().and_then(|r| r.aux.get(&(TABLE, k.clone()))).ok_or_else(invalid)?;
        let mut matches = entries.iter().filter_map(|e| match e {
            PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } if *key == k => Some((old, new)),
            _ => None,
        });
        let (old, new) = matches.next().ok_or_else(invalid)?;
        ensure(matches.next().is_none() && old.is_none() && new.as_deref() == Some(raw.as_slice()))
    };
    inserted(public_key(common_tb1::ASSIGNMENT, assignment))?;
    ensure(state.tb1_common_service_duty(assignment).map_err(|_| invalid())? == Some(duty.clone()))?;
    for (owner, bond) in duty.seats {
        let pointer = bmr1::Duty::CommonService.key(assignment, bond);
        inserted(pointer.clone())?;
        let (funding, index) = state
            .kernel_route_state_v1()
            .ok_or_else(invalid)?
            .aux_row::<(crate::palw_state_v2::PalwBondKeyV2, u64)>(TABLE, &pointer)
            .ok_or_else(invalid)?;
        inserted(bmr1::lot_key(bond, index))?;
        let lot = state.bmr1_lot(bond, index).ok_or_else(invalid)?;
        ensure(
            funding == bond
                && lot.funding == bond
                && lot.index == index
                && lot.owner == owner
                && lot.model == assignment
                && lot.purpose == crate::palw_bmr1::Purpose::CommonService
                && lot.held
                && lot.remaining == duty.exposure_sompi,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    #[test]
    fn partial_slot_deletion_and_competing_authorization_never_replay() {
        let h = Hash64::from_u64_word;
        let point = PalwBlockContextV2 { block: h(4), daa_score: 5, blue_score: 6, subsidy: 0 };
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let slot = public_key(SLOT, h(9));
        let bytes = borsh::to_vec(&h(7)).unwrap();
        let change = |key, old, new| PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new };
        let old = change(public_key(authorization::SUCCESSOR, h(9)), None, Some(borsh::to_vec(&[h(8); 3]).unwrap()));
        validate_snapshot(&route).unwrap();
        check_delta(&state, point, std::slice::from_ref(&old)).unwrap();
        route.aux.insert((TABLE, slot.clone()), bytes.clone());
        assert!(validate_snapshot(&route).is_err());
        state.kernel_route = Some(route);
        for update in [
            old,
            change(slot.clone(), None, Some(bytes.clone())),
            change(slot, Some(bytes.clone()), None),
            change(public_key(ROW, h(7)), Some(bytes), None),
        ] {
            assert!(check_delta(&state, point, &[update]).is_err());
        }
    }
}
