//! The first maturity writes the receipt and any service debit in one
//! transition. Its selected delta can locate claims without paging all prior
//! awards. Payment and spending authority still come from the native state.
use super::super::{
    TABLE,
    maturity_receipt::{DEBIT, MATURE},
};
use crate::{
    Hash64,
    api::ConsensusApi,
    palw_autonomous_income::{MAX_BUNDLE_EVENTS, MAX_PROVENANCE_ROWS, PAGE_ROWS, ServiceIncomeEventV1},
    palw_state_v2::{PalwChainStateV2, PalwDeltaEntryV2, PalwStateDeltaV2},
};
use std::{collections::BTreeMap, io};

fn bad(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn exhausted() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "income provenance scan budget exhausted")
}

impl PalwChainStateV2 {
    /// Candidate IDs only. The caller must match the recorded post-state
    /// root and reopen each recipient's original authorization and custody.
    pub fn moe3_service_delta_claims(&self, delta: &PalwStateDeltaV2) -> io::Result<Vec<Hash64>> {
        if self.last_point() != Some(&delta.point) {
            return Err(bad("income delta differs from its allocation point"));
        }
        let mut rows = BTreeMap::<Hash64, u8>::new();
        const MATURITY: u8 = 1;
        const SERVICE: u8 = 2;
        const ISSUED: u8 = 4;
        let issued = super::super::issued_income::issued_prefix();
        for entry in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
            let (id, flag) = if let Some(id) = key.strip_prefix(MATURE) {
                (id, MATURITY)
            } else if let Some(raw) = key.strip_prefix(DEBIT) {
                let Some((&kind, id)) = raw.split_last() else { return Err(bad("empty service debit key")) };
                if id.len() != 64 || kind > 2 {
                    return Err(bad("invalid maturity debit key"));
                }
                // A later market fill or expiry does not allocate a service payment.
                if kind != 0 {
                    continue;
                }
                (id, SERVICE)
            } else if let Some(id) = key.strip_prefix(issued.as_slice()) {
                (id, ISSUED)
            } else {
                continue;
            };
            let claim = Hash64::from_bytes(id.try_into().map_err(|_| bad("invalid maturity claim key"))?);
            if old.is_some()
                || new.is_none()
                || self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key.clone()))) != new.as_ref()
            {
                return Err(bad("income delta is not the original selected custody insertion"));
            }
            let flags = rows.entry(claim).or_default();
            if *flags & flag != 0 {
                return Err(bad("repeated income delta row"));
            }
            *flags |= flag;
            if rows.len() > MAX_PROVENANCE_ROWS {
                return Err(exhausted());
            }
        }

        let mut claims = Vec::new();
        for (claim, flags) in rows {
            if flags & ISSUED != 0 {
                let receipt = self.moe3_award_receipt(claim).ok_or_else(|| bad("missing immediate service award"))?;
                if flags != ISSUED || receipt.block != delta.point.block {
                    return Err(bad("immediate allocation is mixed with deferred custody or another point"));
                }
                // The source-period recipients are reopened for this claim in
                // moe3_service_income_event, never inferred from the slot key.
                if receipt.bft_paid && receipt.bft != 0 {
                    claims.push(claim);
                }
                continue;
            }
            let view = self
                .moe3_deferred_custody_view(claim)
                .map_err(|_| bad("invalid income custody opening"))?
                .ok_or_else(|| bad("income delta has no locked award"))?;
            if flags & MATURITY == 0
                || view.maturity.is_none_or(|point| point.block != delta.point.block || point.daa != delta.point.daa_score)
                || view.service.is_some() != (flags & SERVICE != 0)
            {
                return Err(bad("income delta lost its paired maturity or service debit"));
            }
            if view.service.is_some() {
                claims.push(claim);
            }
        }
        Ok(claims)
    }

    pub(crate) fn moe3_service_allocation_events(
        &self,
        native: &(impl ConsensusApi + ?Sized),
        recipient: Hash64,
        profile: Hash64,
    ) -> io::Result<(Hash64, Vec<ServiceIncomeEventV1>)> {
        let point = self.last_point().ok_or_else(|| bad("missing income allocation point"))?;
        let root = self.state_root();
        let mut events = Vec::new();
        let mut collect = |event: ServiceIncomeEventV1| -> io::Result<()> {
            if event.allocated_at != point.block
                || event.protocol_profile != profile
                || event.allocated_daa != point.daa_score
                || event.recipient != recipient
            {
                return Err(bad("income bundle changes its original recipient, profile or allocation point"));
            }
            if events.len() == MAX_BUNDLE_EVENTS {
                return Err(bad("income bundle exceeds finite event bound"));
            }
            events.push(event);
            Ok(())
        };

        if let Some((recorded, claims)) = native.palw_autonomous_income_claims_v1(self)? {
            if recorded != root || claims.windows(2).any(|pair| pair[0] >= pair[1]) {
                return Err(bad("income delta root or claim order differs from the selected allocation"));
            }
            if claims.len() > MAX_PROVENANCE_ROWS {
                return Err(exhausted());
            }
            for claim in claims {
                if let Some(event) = self.moe3_service_income_event(claim, recipient)? {
                    collect(event)?;
                }
            }
        } else {
            // A pruned delta is the only reason to use historical discovery.
            // Preserve the finite scan and do not use a partial page result.
            let mut after = None;
            let mut examined = 0;
            loop {
                let (page, next) = self.moe3_service_income_page(recipient, after, PAGE_ROWS)?;
                examined += PAGE_ROWS;
                for event in page.into_iter().filter(|event| event.allocated_at == point.block) {
                    collect(event)?;
                }
                let Some(next) = next else { break };
                if examined >= MAX_PROVENANCE_ROWS {
                    return Err(exhausted());
                }
                after = Some(next);
            }
        }
        events.sort_by_key(|event| event.claim);
        Ok((root, events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::{
        PalwBlockContextV2,
        moe3_award::{
            maturity_receipt::{DebitReceipt, claim_key, debit_key, restore_tests::fixture},
            row,
        },
        qf1_terminal_court::{DEFERRED_AWARD_CONTRACT, POST_FINAL_SUBJECT},
    };

    fn allocation(history: usize) -> (PalwChainStateV2, PalwStateDeltaV2, Hash64) {
        let (mut route, claim, mut locked, award, funding, maturity) = fixture(true);
        let point = PalwBlockContextV2 { block: maturity.matured_at, daa_score: maturity.matured_daa, blue_score: 50, subsidy: 0 };
        let service =
            DebitReceipt::new(0, claim, &maturity, point.block, point.daa_score, funding.outpoint, funding.output_value, award.panel)
                .unwrap();
        let mut entries = Vec::new();
        for (key, bytes) in
            [(claim_key(MATURE, claim), borsh::to_vec(&maturity).unwrap()), (debit_key(claim, 0), borsh::to_vec(&service).unwrap())]
        {
            route.aux.insert((TABLE, key.clone()), bytes.clone());
            entries.push(PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old: None, new: Some(bytes) });
        }
        // Prior locked awards have no debit in this transition.
        for i in 0..history {
            let prior = Hash64::from_u64_word(1000 + i as u64);
            locked.market.claim = prior;
            for prefix in [DEFERRED_AWARD_CONTRACT, POST_FINAL_SUBJECT] {
                let original = route.aux[&(TABLE, claim_key(prefix, claim))].clone();
                route.aux.insert((TABLE, claim_key(prefix, prior)), original);
            }
            for (tag, bytes) in [
                (b'L', borsh::to_vec(&locked).unwrap()),
                (b'r', borsh::to_vec(&award).unwrap()),
                (b'U', borsh::to_vec(&funding).unwrap()),
            ] {
                route.aux.insert((TABLE, row(tag, prior.as_byte_slice())), bytes);
            }
        }
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        state.set_last_point_for_tests(Some(point));
        (state, PalwStateDeltaV2 { point, entries }, claim)
    }

    struct Pruned;
    impl ConsensusApi for Pruned {}

    struct Index(Hash64, Vec<Hash64>);
    impl ConsensusApi for Index {
        fn palw_autonomous_income_claims_v1(&self, _: &PalwChainStateV2) -> io::Result<Option<(Hash64, Vec<Hash64>)>> {
            Ok(Some((self.0, self.1.clone())))
        }
    }

    #[test]
    fn retained_service_delta_bypasses_only_the_unrelated_history_scan() {
        let (state, delta, claim) = allocation(MAX_PROVENANCE_ROWS);
        let claims = state.moe3_service_delta_claims(&delta).unwrap();
        assert_eq!(claims, vec![claim]);
        let recipient = Hash64::from_u64_word(18);
        let profile = Hash64::from_u64_word(25);
        assert_eq!(state.moe3_service_allocation_events(&Pruned, recipient, profile).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        // This fixture has a real service debit but no GC2 Original. The
        // index cannot turn the debit alone into spending authority.
        let root = state.state_root();
        let events = state.moe3_service_allocation_events(&Index(root, claims), recipient, profile).unwrap();
        assert_eq!(events, (root, Vec::new()));
    }

    #[test]
    fn service_delta_rejects_rewrites_duplicates_and_mismatched_selected_bytes() {
        let (state, delta, _) = allocation(0);
        let reject = |candidate: &PalwStateDeltaV2| {
            assert_eq!(state.moe3_service_delta_claims(candidate).unwrap_err().kind(), io::ErrorKind::InvalidData);
        };
        let mut other = delta.clone();
        other.point.daa_score += 1;
        reject(&other);
        other = delta.clone();
        other.entries.reverse();
        assert_eq!(state.moe3_service_delta_claims(&other).unwrap(), state.moe3_service_delta_claims(&delta).unwrap());
        for index in 0..2 {
            let mut missing = delta.clone();
            missing.entries.remove(index);
            reject(&missing);
            let mut repeated = delta.clone();
            repeated.entries.push(delta.entries[index].clone());
            reject(&repeated);
            for change in 0..4 {
                let mut changed = delta.clone();
                let PalwDeltaEntryV2::KernelRouteRow { key, old, new, .. } = &mut changed.entries[index] else { unreachable!() };
                match change {
                    0 => *old = new.clone(),
                    1 => *new = None,
                    2 => new.as_mut().unwrap()[0] ^= 1,
                    _ => key.push(0),
                }
                reject(&changed);
            }
        }
    }

    #[test]
    fn missing_delta_allows_bounded_fallback_but_inconsistent_index_never_does() {
        let (state, _, claim) = allocation(0);
        let read = |reader: &dyn ConsensusApi| {
            state.moe3_service_allocation_events(reader, Hash64::from_u64_word(18), Hash64::from_u64_word(25))
        };
        let root = state.state_root();
        assert_eq!(read(&Pruned).unwrap(), (root, Vec::new()));
        assert_eq!(read(&Index(Hash64::default(), vec![claim])).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(read(&Index(root, vec![claim, claim])).unwrap_err().kind(), io::ErrorKind::InvalidData);
        struct Corrupt;
        impl ConsensusApi for Corrupt {
            fn palw_autonomous_income_claims_v1(&self, _: &PalwChainStateV2) -> io::Result<Option<(Hash64, Vec<Hash64>)>> {
                Err(bad("corrupt retained delta"))
            }
        }
        assert_eq!(read(&Corrupt).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
