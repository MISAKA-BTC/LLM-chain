//! Read-only T13 quote. One carrier and four registrations. A successful
//! observation creates no fee grant, reservation, retry or spend permission.
use super::{PalwChainStateV2, moe3_award::funding_owner_key, qf1_terminal_court::TABLE};
use crate::{Hash64, tx::TransactionOutpoint};
use std::io::{Error, ErrorKind, Result};

pub type Sources = [(TransactionOutpoint, u64); 5];
pub const WIDTH: usize = 5 * (64 + 4 + 8);

pub fn check(
    state: &PalwChainStateV2,
    sources: &Sources,
    mut selected_amount: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> Result<()> {
    let points = sources.map(|(point, _)| point);
    let invalid = || Error::new(ErrorKind::InvalidData, "unavailable or encumbered initial recovery input");
    let route = state.kernel_route_state_v1().ok_or_else(invalid)?;
    for (i, &(point, minimum)) in sources.iter().enumerate() {
        if point.transaction_id == Hash64::default()
            || minimum == 0
            || points[..i].contains(&point)
            || selected_amount(&point).is_none_or(|amount| amount < minimum)
            || state.external_payout_reserved(&point)?
            || route.aux.contains_key(&(TABLE, funding_owner_key(point)))
        {
            return Err(invalid());
        }
    }
    if state.external_payout_conflicts(&points)? {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};

    #[test]
    fn all_five_must_be_selected_independent_unspent_and_not_awards() {
        let h = Hash64::from_u64_word;
        let mut state = PalwChainStateV2::genesis();
        let sources: Sources = std::array::from_fn(|i| (TransactionOutpoint::new(h(8), i as u32), 11));
        assert_eq!(borsh::to_vec(&sources).unwrap().len(), WIDTH);
        assert!(check(&state, &sources, |_| Some(11)).is_err());
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        check(&state, &sources, |_| Some(11)).unwrap();
        for i in 0..5 {
            let mut bad = sources;
            bad[i] = sources[(i + 1) % 5];
            assert!(check(&state, &bad, |_| Some(11)).is_err());
            assert!(check(&state, &sources, |p| (p.index != i as u32).then_some(11)).is_err());
            bad[i] = (sources[i].0, 12);
            assert!(check(&state, &bad, |_| Some(11)).is_err());
            let row = (TABLE, funding_owner_key(sources[i].0));
            state.kernel_route.as_mut().unwrap().aux.insert(row.clone(), vec![]);
            assert!(check(&state, &sources, |_| Some(11)).is_err());
            state.kernel_route.as_mut().unwrap().aux.remove(&row);
        }
        check(&state, &sources, |_| Some(11)).unwrap();
    }
}
