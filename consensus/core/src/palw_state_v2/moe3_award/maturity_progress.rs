//! Consensus-bounded round-robin nomination and resumable G14 search.
use super::*;
use super::super::qf1_terminal_court::{EconomicAnchorCursor, EconomicAnchorRow, deferred_award_contract};
use super::maturity_candidate::on_candidate_chain;
use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Included};

mod observation;
pub(super) use observation::observe_g14;

pub(super) const CURSOR: &[u8] = b"MOE3/v5/maturity-cursor";
pub(super) const SEARCH: &[u8] = b"MOE3/v5/maturity-search/";
pub(super) const SEARCH_HEADER_BYTES: usize = 150;
pub(super) const ANCHOR_BYTES: usize = 216;

/// Values are supplied by the active, authenticated protocol profile. The
/// original contract's positive depth is checked against max_original_depth.
#[derive(Clone, Copy, Debug)]
pub struct DeferredMaturityBudget {
    pub max_original_depth: u64,
    pub max_custody_bytes: usize,
    pub max_progress_bytes: usize,
}

/// Upper bounds reserved before decoding variable records or scanning history.
/// An anchor unit includes its fixed Court/Final/ownership reads and ancestry
/// probes; the processor maps these units to the native work schedule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeferredMaturityCharge {
    pub anchor_visits: usize,
    pub custody_bytes: usize,
    pub progress_read_bytes: usize,
    pub progress_write_bytes: usize,
    pub keep_bytes: usize,
}

impl DeferredMaturityBudget {
    pub(super) fn bounds(self, depth: u64) -> Result<(usize, usize, usize), &'static str> {
        if depth == 0 || depth > self.max_original_depth {
            return Err("v5 maturity depth exceeds the original policy bound");
        }
        let (depth, visits, bytes) = Self::dimensions(depth)?;
        if bytes > self.max_progress_bytes || self.max_custody_bytes == 0 {
            return Err("v5 maturity profile cannot hold the original contract");
        }
        Ok((depth, visits, bytes))
    }

    fn dimensions(depth: u64) -> Result<(usize, usize, usize), &'static str> {
        if depth == 0 { return Err("zero maturity depth"); }
        let visits = depth.checked_mul(2).and_then(|n| n.checked_add(1))
            .and_then(|n| usize::try_from(n).ok()).ok_or("v5 maturity visit bound overflows")?;
        let depth = usize::try_from(depth).map_err(|_| "v5 maturity depth does not fit native size")?;
        let bytes = depth.checked_mul(ANCHOR_BYTES).and_then(|n| SEARCH_HEADER_BYTES.checked_add(n))
            .ok_or("v5 maturity search byte bound overflows")?;
        Ok((depth, visits, bytes))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub(in crate::palw_state_v2) struct MaturitySearch {
    version: u8,
    award: Hash64,
    policy: Hash64,
    depth: u64,
    before: u64,
    done: bool,
    pub anchors: Vec<EconomicAnchorRow>,
}

impl MaturitySearch {
    pub(in crate::palw_state_v2) fn new(award: Hash64, policy: Hash64, depth: u64) -> Self {
        Self { version: 1, award, policy, depth, before: 0, done: false, anchors: Vec::new() }
    }

    pub(in crate::palw_state_v2) fn decode(
        raw: &[u8], award: Hash64, policy: Hash64, depth: u64, max_bytes: usize,
    ) -> Result<Self, &'static str> {
        // Borsh's Vec length must be bounded before it can allocate.
        if raw.len() < SEARCH_HEADER_BYTES || raw.len() > max_bytes {
            return Err("v5 maturity search exceeds its serialized bound");
        }
        let count = u32::from_le_bytes(raw[146..150].try_into().map_err(|_| "invalid maturity search count")?) as usize;
        if u64::try_from(count).ok().is_none_or(|n| n > depth)
            || count.checked_mul(ANCHOR_BYTES).and_then(|n| SEARCH_HEADER_BYTES.checked_add(n)) != Some(raw.len()) {
            return Err("v5 maturity search has an unbounded anchor vector");
        }
        let value: Self = borsh::from_slice(raw).map_err(|_| "malformed v5 maturity search")?;
        if value.version != 1 || value.award != award || value.policy != policy || value.depth != depth
            || value.anchors.windows(2).any(|rows| rows[0].ordinal <= rows[1].ordinal) {
            return Err("v5 maturity search differs from its original contract");
        }
        let mut claims = BTreeSet::new();
        let mut blocks = BTreeSet::new();
        if value.anchors.iter().any(|row| row.ordinal == 0 || !claims.insert(row.claim) || !blocks.insert(row.block)) {
            return Err("v5 maturity search repeats an anchor identity");
        }
        Ok(value)
    }

    /// Restoration checks the immutable index only. A later Court hold
    /// removes a hint on its next visit, not the right to restore the state.
    pub(super) fn check_originals(
        &self, route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1, claim: Hash64,
        award_blue: u64, award_daa: u64,
    ) -> Result<(), &'static str> {
        if self.depth == 0 || super::super::gc2_original_receipt::read_source(route, claim)
            .map_err(|_| "invalid G14 progress source")?.is_some() {
            return Err("wrong maturity search contract");
        }
        if self.before != 0 && EconomicAnchorRow::at(route, self.before)?.blue <= award_blue {
            return Err("G14 cursor is not after its award");
        }
        for anchor in &self.anchors {
            if anchor.claim == claim || anchor.block == self.award || anchor.blue <= award_blue || anchor.daa < award_daa
                || EconomicAnchorRow::at(route, anchor.ordinal)? != *anchor
                || super::super::gc2_original_receipt::read_source(route, anchor.claim)
                    .map_err(|_| "invalid G14 progress anchor contract")?.is_some()
            {
                return Err("G14 progress changed its selected anchor");
            }
        }
        Ok(())
    }

    pub(super) fn key(claim: Hash64) -> Vec<u8> {
        [SEARCH, claim.as_byte_slice()].concat()
    }
}

/// Only the parent's immutable custody rows participate. Candidate-local awards
/// are first eligible on a following block. A terminal/held row still advances
/// this cursor; no local arrival order or caller-nominated Claim participates.
pub(super) fn next_claim(parent: &PalwChainStateV2) -> Result<Option<Hash64>, &'static str> {
    let route = parent.kernel_route.as_ref().ok_or("missing maturity cursor parent")?;
    let prefix = row(b'L', &[]);
    let end = (TABLE, row(b'M', &[]));
    let cursor = route.aux.get(&(TABLE, CURSOR.to_vec())).map(|raw| {
        if raw.len() != 64 { return Err("invalid maturity Claim cursor"); }
        let claim = Hash64::from_bytes(raw.as_slice().try_into().map_err(|_| "invalid maturity Claim cursor")?);
        if !route.aux.contains_key(&(TABLE, row(b'L', claim.as_byte_slice()))) {
            return Err("maturity cursor no longer has its immutable custody");
        }
        Ok(claim)
    }).transpose()?;
    let lower = match cursor {
        Some(claim) => Excluded((TABLE, row(b'L', claim.as_byte_slice()))),
        None => Included((TABLE, prefix.clone())),
    };
    let found = route.aux.range((lower, Excluded(end.clone()))).next()
        .or_else(|| route.aux.range((Included((TABLE, prefix.clone())), Excluded(end))).next());
    found.map(|((table, key), _)| {
        if *table != TABLE || !key.starts_with(&prefix) || key.len() != prefix.len() + 64 {
            return Err("malformed v5 maturity custody index");
        }
        Ok(Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_| "invalid maturity custody Claim")?))
    }).transpose()
}

/// A retained nomination is not a credit. Bind its original terms to the
/// selected parent and apply the candidate's Court decisions, including a
/// newly rejected case. Never require a second waiting period on dismissal.
pub(super) fn anchor_ready(
    parent: &PalwChainStateV2, current: &PalwChainStateV2, row: &EconomicAnchorRow, daa: u64,
) -> Result<bool, &'static str> {
    Ok(parent.qf1_same_v5_anchor(row)? && current.qf1_same_v5_anchor(row)?
        && current.qf1_same_v5_final_contract(parent, row.claim)?
        && current.qf1_v5_release_court_ready(row.claim, daa)?)
}

pub(super) fn eligible(
    parent: &PalwChainStateV2, current: &PalwChainStateV2, selected_parent: Hash64,
    candidate: Hash64, claim: Hash64, award: Hash64, award_blue: u64, row: &EconomicAnchorRow,
    ancestry: &mut impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
) -> Result<bool, &'static str> {
    let point = current.last_point().ok_or("missing maturity search point")?;
    Ok(row.ordinal != 0 && row.claim != claim && row.block != award && row.blue > award_blue && row.daa <= point.daa_score
        && anchor_ready(parent, current, row, point.daa_score)?
        && on_candidate_chain(award, row.block, selected_parent, candidate, ancestry)?
        && on_candidate_chain(row.block, selected_parent, selected_parent, candidate, ancestry)?)
}

/// A pass preserves eligible candidates already found and resumes below its
/// last ordinal. Exhaustion starts a new pass on the *next* visit, including
/// newly added anchors, without discarding the previously accepted candidates.
pub(in crate::palw_state_v2) fn advance_search(
    parent: &PalwChainStateV2, current: &PalwChainStateV2, selected_parent: Hash64, candidate: Hash64,
    claim: Hash64, award_blue: u64, mut search: MaturitySearch, visits: usize,
    ancestry: &mut impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
) -> Result<MaturitySearch, &'static str> {
    let depth = usize::try_from(search.depth).map_err(|_| "invalid native maturity depth")?;
    let retained_reads = search.anchors.len();
    let mut kept = Vec::with_capacity(depth);
    for anchor in search.anchors.drain(..) {
        if eligible(parent, current, selected_parent, candidate, claim, search.award, award_blue, &anchor, ancestry)? {
            kept.push(anchor);
        }
    }
    search.anchors = kept;
    // Reserve another d fixed anchor validations for the final custody gate.
    // Thus even a successful visit, including that gate, is at most 2d+1.
    let mut left = visits.checked_sub(retained_reads).and_then(|n| n.checked_sub(depth))
        .ok_or("v5 maturity search exceeded its reserved validation bound")?;
    let mut cursor = if search.done || search.before == 0 {
        EconomicAnchorCursor::Newest
    } else { EconomicAnchorCursor::Before(search.before) };
    search.done = false;
    let mut claims: BTreeSet<_> = search.anchors.iter().map(|r| r.claim).collect();
    let mut blocks: BTreeSet<_> = search.anchors.iter().map(|r| r.block).collect();
    let mut ordinals: BTreeSet<_> = search.anchors.iter().map(|r| r.ordinal).collect();
    while search.anchors.len() < depth && left > 0 && cursor != EconomicAnchorCursor::Done {
        // One row at a time lets duplicates from a later pass consume a read
        // without using a candidate slot or allocating an unbounded page.
        let page = parent.qf1_filter_economic_anchor_page(award_blue, cursor, 1, |anchor| {
            if ordinals.contains(&anchor.ordinal) { return Ok(false); }
            if !eligible(parent, current, selected_parent, candidate, claim, search.award, award_blue, anchor, ancestry)? {
                return Ok(false);
            }
            if !claims.insert(anchor.claim) || !blocks.insert(anchor.block) {
                return Err("selected maturity anchors repeat a Claim or block");
            }
            ordinals.insert(anchor.ordinal);
            Ok(true)
        })?;
        left = left.checked_sub(page.read).ok_or("maturity anchor read charge underflow")?;
        cursor = page.next;
        search.anchors.extend(page.eligible);
    }
    search.anchors.sort_by(|a,b| b.ordinal.cmp(&a.ordinal));
    match cursor {
        EconomicAnchorCursor::Newest => { search.before = 0; search.done = false; }
        EconomicAnchorCursor::Before(ordinal) => { search.before = ordinal; search.done = false; }
        EconomicAnchorCursor::Done => { search.done = true; }
    }
    Ok(search)
}

/// Preflight the exact immutable contract before a variable-size allocation.
pub(super) fn selected_contract(
    parent: &PalwChainStateV2, claim: Hash64, budget: DeferredMaturityBudget,
) -> Result<(LockedAward, AwardReceipt, usize, usize, usize), &'static str> {
    let route = parent.kernel_route.as_ref().ok_or("missing maturity parent contract")?;
    let raw = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice()))).ok_or("missing maturity custody")?;
    if raw.len() > budget.max_custody_bytes { return Err("maturity custody exceeds its serialized bound"); }
    let terms = deferred_award_contract(route, claim).ok_or("missing maturity original policy")?;
    let (depth, visits, bytes) = budget.bounds(terms.economic_depth)?;
    let locked = LockedAward::decode_bounded(raw,budget.max_custody_bytes)?;
    let award_raw = route.aux.get(&(TABLE,row(b'r',claim.as_byte_slice()))).ok_or("missing maturity award")?;
    if award_raw.len() > budget.max_custody_bytes { return Err("maturity award exceeds its serialized bound"); }
    let award: AwardReceipt = borsh::from_slice(award_raw).map_err(|_| "malformed maturity award")?;
    if locked.policy != terms.policy_digest { return Err("maturity custody changed its original policy"); }
    Ok((locked, award, depth, visits, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maturity_bounds_reject_zero_original_limit_overflow_and_short_storage() {
        let budget = DeferredMaturityBudget { max_original_depth: 30, max_custody_bytes: 65536, max_progress_bytes: 6630 };
        assert_eq!(budget.bounds(30), Ok((30,61,6630)));
        for depth in [0,31,u64::MAX] { assert!(budget.bounds(depth).is_err()); }
        assert!(DeferredMaturityBudget { max_progress_bytes:6629,..budget }.bounds(30).is_err());
        assert!(DeferredMaturityBudget { max_original_depth:u64::MAX,..budget }.bounds(u64::MAX).is_err());
    }

    #[test]
    fn maturity_search_binds_contract_and_rejects_length_before_allocation() {
        let h = Hash64::from_u64_word;
        let mut value = MaturitySearch::new(h(1),h(2),2);
        value.anchors.push(EconomicAnchorRow { ordinal:4,claim:h(4),subject:h(5),block:h(6),daa:8,blue:9 });
        let bytes = borsh::to_vec(&value).unwrap();
        assert_eq!(bytes.len(),SEARCH_HEADER_BYTES+ANCHOR_BYTES);
        assert_eq!(MaturitySearch::decode(&bytes,h(1),h(2),2,582).unwrap(),value);
        assert!(MaturitySearch::decode(&bytes,h(2),h(2),2,582).is_err());
        let mut malicious = bytes.clone();
        malicious[146..150].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(MaturitySearch::decode(&malicious,h(1),h(2),2,usize::MAX).is_err());
        value.anchors.push(value.anchors[0]);
        assert!(MaturitySearch::decode(&borsh::to_vec(&value).unwrap(),h(1),h(2),2,582).is_err());
    }
}

impl LockedAward {
    /// Bound both variable vectors before allocating. The quote and anchor are
    /// fixed-size Copy records; service rows are exactly Hash64 + u64.
    pub(crate) fn decode_bounded(raw:&[u8],max_bytes:usize)->Result<Self,&'static str> {
        use borsh::BorshDeserialize;
        if raw.len()>max_bytes {return Err("maturity custody exceeds its serialized bound")}
        let mut input=raw;
        let subject=Hash64::deserialize(&mut input).map_err(|_|"invalid custody subject")?;
        let policy=Hash64::deserialize(&mut input).map_err(|_|"invalid custody policy")?;
        let award_daa=u64::deserialize(&mut input).map_err(|_|"invalid custody award DAA")?;
        let award_blue=u64::deserialize(&mut input).map_err(|_|"invalid custody award blue")?;
        let output_remainder=u64::deserialize(&mut input).map_err(|_|"invalid custody remainder")?;
        let bft_service_planned=bool::deserialize(&mut input).map_err(|_|"invalid custody BFT plan")?;
        let claim=Hash64::deserialize(&mut input).map_err(|_|"invalid custody pending Claim")?;
        let source_root=Hash64::deserialize(&mut input).map_err(|_|"invalid custody source root")?;
        let reservation_digest=Hash64::deserialize(&mut input).map_err(|_|"invalid custody reservation digest")?;
        let n=u32::deserialize(&mut input).map_err(|_|"invalid custody reservation length")? as usize;
        if n>input.len() || n>max_bytes {return Err("unbounded custody reservation vector")}
        let reservation_bytes=input[..n].to_vec();
        input=&input[n..];
        let offer=crate::palw_model_market_v1::moe2::settlement::Moe2PreDrawQuote::deserialize(&mut input)
            .map_err(|_|"invalid custody original quote")?;
        let anchor=MarketAmounts::deserialize(&mut input).map_err(|_|"invalid custody market anchor")?;
        let count=u32::deserialize(&mut input).map_err(|_|"invalid custody service length")? as usize;
        if count.checked_mul(72)!=Some(input.len()) {return Err("unbounded custody service vector")}
        let mut service=Vec::with_capacity(count);
        for _ in 0..count {
            service.push(<(Hash64,u64)>::deserialize(&mut input).map_err(|_|"invalid custody service row")?);
        }
        Ok(Self{subject,policy,award_daa,award_blue,output_remainder,bft_service_planned,
            market:PendingMarket{claim,source_root,reservation_digest,reservation_bytes,offer,anchor},service})
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;
    #[test]
    fn maturity_claim_cursor_wraps_and_does_not_require_pending_status(){
        let h=Hash64::from_u64_word;
        let mut state=PalwChainStateV2::genesis();
        let mut route=crate::palw_kernel_route_v1::PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(10),h(11)),None,Default::default());
        for claim in [h(1),h(2),h(3)] {route.aux.insert((TABLE,row(b'L',claim.as_byte_slice())),vec![]);}
        state.kernel_route=Some(route);
        for expected in [h(1),h(2),h(3),h(1)] {
            assert_eq!(next_claim(&state).unwrap(),Some(expected));
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE,CURSOR.to_vec()),borsh::to_vec(&expected).unwrap());
        }
        state.kernel_route.as_mut().unwrap().aux.insert((TABLE,CURSOR.to_vec()),borsh::to_vec(&h(99)).unwrap());
        assert!(next_claim(&state).is_err());
    }
}
