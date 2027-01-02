//! Consumption of a signed winner slot survives budget retirement. The
//! receipt identifies its owner and the certified last DAA for material.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_state_v2::qf1_terminal_court::WINNER_TRACE_DESCRIPTOR;

pub(super) fn qualified(route: &PalwKernelRouteStateV1, claim: Hash64) -> bool {
    route.aux.contains_key(&(TABLE, [WINNER_TRACE_DESCRIPTOR.as_slice(), claim.as_byte_slice()].concat()))
}

pub(super) fn permit(route: &PalwKernelRouteStateV1, reservation: Hash64) -> Result<Option<(Hash64, u64)>, &'static str> {
    route
        .aux
        .get(&(TABLE, row(b'G', reservation.as_byte_slice())))
        .map(|bytes| borsh::from_slice(bytes).map_err(|_| "invalid MOE3 winner permit"))
        .transpose()
}

/// Historical receipts may predate both the winner marker and source binding.
pub(crate) fn award_permit_horizon(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    reservation: Hash64,
) -> Result<Option<u64>, &'static str> {
    match permit(route, reservation)? {
        Some((owner, horizon)) if owner == claim => Ok(Some(horizon)),
        Some(_) => Err("MOE3 signed slot belongs to another award"),
        None if qualified(route, claim) || route.aux.contains_key(&(TABLE, row(b'U', claim.as_byte_slice()))) => {
            Err("MOE3 award missing its signed permit")
        }
        None => Ok(None),
    }
}

pub(crate) fn validate_winner_permits(route: &PalwKernelRouteStateV1, court_window: Option<u64>) -> Result<(), &'static str> {
    // Both indexes are ordered. Historical awards have no winner registration
    // marker, so restoring them needs neither a synthetic permit nor a rewrite.
    for ((_, key), bytes) in
        route.aux.range((TABLE, b"MOE3G".to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(b"MOE3G"))
    {
        let (claim, horizon): (Hash64, u64) = borsh::from_slice(bytes).map_err(|_| "invalid MOE3 winner permit")?;
        let receipt: AwardReceipt = route.aux_row(TABLE, &row(b'r', claim.as_byte_slice())).ok_or("winner permit missing award")?;
        receipt.check_conservation()?;
        if key[5..] != receipt.reservation.as_bytes()[..] {
            return Err("consumed permit differs from award reservation");
        }
        if !qualified(route, claim) {
            if route.aux_row::<IssuedFunding>(TABLE, &row(b'U', claim.as_byte_slice())).is_none() {
                return Err("consumed slot lacks winner registration or issued funding");
            }
            continue;
        }
        if let Some((_, expected)) = super::super::qf1_terminal_court::post_final_permit_horizon(route, claim)? {
            if horizon != expected {
                return Err("winner permit differs from post-Final liability horizon");
            }
            continue;
        }
        let (_, original_deadline): (Hash64, u64) =
            route.aux_row(TABLE, &super::key(b'R', &claim.as_bytes())).ok_or("winner permit missing Original")?;
        // Public FOW1 keeps the signed Original deadline as its liability start,
        // including when the successful Final itself was included later.
        if court_window.is_some_and(|window| {
            crate::palw_panel_var_v1::palw_panel_liability_expiry_v1(original_deadline, window).saturating_sub(1) != horizon
        }) {
            return Err("winner permit differs from certified liability horizon");
        }
    }
    for ((_, key), _) in route
        .aux
        .range((TABLE, WINNER_TRACE_DESCRIPTOR.to_vec())..)
        .take_while(|((table, key), _)| *table == TABLE && key.starts_with(WINNER_TRACE_DESCRIPTOR))
    {
        let id: [u8; 64] = key[WINNER_TRACE_DESCRIPTOR.len()..].try_into().map_err(|_| "invalid winner claim key")?;
        let Some(bytes) = route.aux.get(&(TABLE, row(b'r', &id))) else { continue };
        let receipt: AwardReceipt = borsh::from_slice(bytes).map_err(|_| "invalid winner award")?;
        receipt.check_conservation()?;
        award_permit_horizon(route, Hash64::from_bytes(id), receipt.reservation)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Funding-bound awards may predate winner registration. Their certified
    /// Final still fixes the inclusive horizon used by material GC.
    pub(crate) fn check_funded_permit_horizons(&self, window: u64) -> Result<(), &'static str> {
        use crate::palw_security_certification_v1::{
            PALW_SECURITY_CERTIFICATION_TABLE_V1, PalwClaimCertificationRowV1, certification_fow1_key_v1,
        };
        let Some(route) = self.kernel_route_state_v1() else { return Ok(()) };
        for ((_, key), raw) in
            route.aux.range((TABLE, b"MOE3U".to_vec())..).take_while(|((table, key), _)| *table == TABLE && key.starts_with(b"MOE3U"))
        {
            let claim = Hash64::from_bytes(key[5..].try_into().map_err(|_| "invalid MOE3 funding claim")?);
            let funding: IssuedFunding = borsh::from_slice(raw).map_err(|_| "invalid MOE3 funding")?;
            let receipt = self.moe3_award_receipt(claim).ok_or("funded permit missing award")?;
            let (owner, horizon) = permit(route, receipt.reservation)?.ok_or("funded award missing permit")?;
            if owner != claim {
                return Err("funded permit owner differs from award");
            }
            if let Some((subject, expected)) = super::super::qf1_terminal_court::post_final_permit_horizon(route, claim)? {
                if self
                    .qf1_final_attempt_owner_for_claim(claim, &funding.attempt)
                    .map_err(|_| "invalid full-width funded Final owner")?
                    != Some(subject)
                    || horizon != expected
                {
                    return Err("funded permit differs from post-Final liability horizon");
                }
                continue;
            }
            let (original, deadline) = self.qf1_original_receipt(claim).ok_or("funded permit missing Original")?;
            let start = if let Some(block) = self.fow1_public_original(claim) {
                if block != original {
                    return Err("public Original differs from funded award");
                }
                deadline
            } else {
                let subject = self
                    .qf1_final_attempt_owner_for_claim(claim, &funding.attempt)
                    .map_err(|_| "invalid full-width funded Final owner")?
                    .ok_or("funded permit missing Final")?;
                let certification: PalwClaimCertificationRowV1 = route
                    .aux_row(PALW_SECURITY_CERTIFICATION_TABLE_V1, &certification_fow1_key_v1(&subject.as_bytes()))
                    .ok_or("funded permit missing certification")?;
                if certification.claim != claim.as_bytes()
                    || certification.final_daa < deadline
                    || !certification.outcome.is_some_and(|(outcome, _)| outcome.certifies())
                {
                    return Err("funded permit certification differs from award");
                }
                certification.final_daa
            };
            if crate::palw_panel_var_v1::palw_panel_liability_expiry_v1(start, window).saturating_sub(1) != horizon {
                return Err("funded permit differs from certified liability horizon");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    #[test]
    fn restored_award_requires_a_permit_only_for_ticket_qualified_registration() {
        let id = Hash64::from_u64_word;
        let claim = id(2);
        let slot = id(3);
        let table = TABLE;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(10), id(11)), None, Default::default());
        let receipt = AwardReceipt {
            source: id(4),
            block: id(5),
            work: id(6),
            model: id(7),
            reservation: slot,
            miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(8), 0)),
            coinbase: 100,
            purchase: 70,
            lp_cash: 20,
            panel: 5,
            bft: 5,
            bft_authority: id(9),
            bft_paid: false,
            deadline: 10,
            market_terminal: None,
            unallocated_cash: 0,
            gross_atoms: 0,
            lp_atoms: 0,
            miner_atoms: 0,
        };
        route.aux.insert((table, row(b'r', claim.as_byte_slice())), borsh::to_vec(&receipt).unwrap());
        assert!(validate_winner_permits(&route, Some(10)).is_ok());
        let permit_key = (table, row(b'G', slot.as_byte_slice()));
        route.aux.insert(permit_key.clone(), borsh::to_vec(&(claim, 19u64)).unwrap());
        assert!(validate_winner_permits(&route, Some(10)).is_err());
        let binding_key = (table, row(b'U', claim.as_byte_slice()));
        let binding = IssuedFunding {
            outpoint: crate::tx::TransactionOutpoint::new(id(18), 0),
            output_value: 100,
            attempt: [8; 32],
            source_daa: 5,
            expiry_close_slot: None,
        };
        route.aux.insert(binding_key.clone(), borsh::to_vec(&binding).unwrap());
        assert!(validate_winner_permits(&route, Some(10)).is_ok());
        route.aux.remove(&permit_key);
        assert!(award_permit_horizon(&route, claim, slot).is_err());
        route.aux.remove(&binding_key);
        assert_eq!(award_permit_horizon(&route, claim, slot), Ok(None));
        route
            .aux
            .insert((table, [WINNER_TRACE_DESCRIPTOR.as_slice(), claim.as_byte_slice()].concat()), borsh::to_vec(&id(12)).unwrap());
        assert!(validate_winner_permits(&route, Some(10)).is_err());
        route.aux.insert((table, super::super::key(b'R', &claim.as_bytes())), borsh::to_vec(&(id(15), 10u64)).unwrap());
        let permit = (table, row(b'G', slot.as_byte_slice()));
        route.aux.insert(permit.clone(), borsh::to_vec(&(claim, 19u64)).unwrap());
        assert!(validate_winner_permits(&route, Some(10)).is_ok());
        // The market retry uses the consumed permit even when there is no current MAD2 YES.
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route.clone());
        assert!(state.market_retry_authorized(claim, &receipt, 10, Some(0)).unwrap());
        assert!(!state.market_retry_authorized(id(22), &receipt, 10, Some(0)).unwrap());
        let stop = super::super::key(b's', &receipt.model.as_bytes());
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE, stop), borsh::to_vec(&(id(23), 1u64, 1u64)).unwrap());
        assert!(!state.market_retry_authorized(claim, &receipt, 10, Some(0)).unwrap());
        route.aux.insert(permit.clone(), borsh::to_vec(&(claim, 18u64)).unwrap());
        assert!(validate_winner_permits(&route, Some(10)).is_err());
        route.aux.insert(permit.clone(), borsh::to_vec(&(id(13), 19u64)).unwrap());
        assert!(validate_winner_permits(&route, Some(10)).is_err());
        route.aux.insert(permit, vec![]);
        assert!(validate_winner_permits(&route, Some(10)).is_err());
    }
}
