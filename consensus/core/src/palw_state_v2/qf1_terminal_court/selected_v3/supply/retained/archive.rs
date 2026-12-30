//! The operator payment reader may need an older, already released
//! Original. The live import and the consensus writer never use this path.
use super::*;
use crate::palw_state_v2::qf1_terminal_court::{
    MATERIAL_DUE, OPENING_BYTES, OPENING_PART, PARAMETER_PART, SOURCE_PART, shared_openings, shared_parameters,
};
use crate::palw_tb1::winner_clock::Deadlines;

fn any(route: &Route, tag: &[u8; 8], id: Hash64) -> bool {
    let p = public_key(tag, id);
    route.aux.range((TABLE, p.clone())..).next().is_some_and(|((table, k), _)| *table == TABLE && k.starts_with(&p))
}

// The time horizon alone is not a release. The same selected update
// removes the due row, the byte counter and the Claim's entire opening
// stock. A retained EXEC may have other owners and stays authoritative.
fn released(route: &Route, claim: Hash64, now: u64, clock: Deadlines, held: impl FnOnce() -> io::Result<bool>) -> io::Result<bool> {
    let due = [MATERIAL_DUE.as_slice(), &clock.material_until.to_be_bytes(), claim.as_byte_slice()].concat();
    if now <= clock.material_until || now <= clock.hard_until || route.aux.contains_key(&(TABLE, due)) || held()? {
        return Ok(false);
    }
    Ok(![OPENING_BYTES, OPENING_PART, PARAMETER_PART, shared_parameters::LINK, shared_openings::RECORD, shared_openings::NODE]
        .into_iter()
        .any(|tag| any(route, tag, claim)))
}

impl State {
    /// A read-only witness scoped to this exact payment parent. A missing
    /// retained source during its custody window still blocks the query.
    pub fn gc2_released_payment_material_v3(&self, claim: Hash64) -> io::Result<Option<court::ReleasedPaymentMaterial<'_>>> {
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let Some(row) = read::<Selected>(route, CLAIM, claim)? else { return Ok(None) };
        let Some(lock) = row.locked else { return Ok(None) };
        let tip = Observed::new(self.last_point().ok_or_else(invalid)?, self)?;
        let clock = self.qf1_deadlines(claim).ok_or_else(invalid)?;
        if row.claim != claim || !tip.follows(lock) || self.qf1_original_receipt(claim).map(|p| p.0) != Some(row.original.block) {
            return Err(invalid());
        }
        if !released(route, claim, tip.daa, clock, || self.qf1_material_required_at_tip(claim))? {
            return Ok(None);
        }
        for id in [row.original.block, self.qf1_source_close(claim).ok_or_else(invalid)?] {
            if self.qf1_source_extent_v1(id)?.is_none() && any(route, SOURCE_PART, id) {
                return Err(invalid());
            }
        }
        Ok(Some(court::ReleasedPaymentMaterial { state: self, claim }))
    }
}

impl court::ReleasedPaymentMaterial<'_> {
    /// The selected body and its original reply marker still have to
    /// authenticate the actual message. Only the released cache is absent.
    pub fn check_reply_v3(&self, account: &court::MaterialAccount, at: Observed, body: &Block) -> io::Result<()> {
        account.selected_reply(self.state, self.claim, at, body).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    #[test]
    fn payment_history_waits_for_actual_material_release_and_never_masks_a_partial_opening() {
        let h = Hash64::from_u64_word;
        let claim = h(3);
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let clock = Deadlines {
            accepted: 10,
            notice_until: 20,
            hard_until: 30,
            material_until: 40,
            liability_until: 50,
            evidence_bytes: 400,
            source_body_bytes: 800,
            max_position_tiles: 5,
        };
        let due = (TABLE, [MATERIAL_DUE.as_slice(), &clock.material_until.to_be_bytes(), claim.as_byte_slice()].concat());
        assert!(!released(&route, claim, 40, clock, || panic!("inclusive deadline")).unwrap());
        route.aux.insert(due.clone(), vec![1]);
        assert!(!released(&route, claim, 41, clock, || panic!("release still scheduled")).unwrap());
        route.aux.remove(&due);
        assert!(!released(&route, claim, 41, clock, || Ok(true)).unwrap());
        let missing = released(&route, claim, 41, clock, || Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        for tag in
            [OPENING_BYTES, OPENING_PART, PARAMETER_PART, shared_parameters::LINK, shared_openings::RECORD, shared_openings::NODE]
        {
            let k = (TABLE, public_key(tag, claim));
            route.aux.insert(k.clone(), vec![]);
            assert!(!released(&route, claim, 41, clock, || Ok(false)).unwrap());
            route.aux.remove(&k);
        }
        let foreign = [public_key(shared_openings::NODE, h(4)), vec![1; 14]].concat();
        route.aux.insert((TABLE, foreign), vec![1; 64]);
        assert!(released(&route, claim, 41, clock, || Ok(false)).unwrap());
        let ours = [public_key(shared_openings::NODE, claim), vec![1; 14]].concat();
        route.aux.insert((TABLE, ours), vec![1; 64]);
        assert!(!released(&route, claim, 41, clock, || Ok(false)).unwrap());
    }
}
