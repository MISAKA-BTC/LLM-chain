//! Bounded discovery of eligible work from selected native receipts. A cursor
//! is only a search hint. Every saved work is proved on the new candidate's
//! SecurityParent path before it can create a monetary receipt.
use super::{*, maturity_progress::MaturitySearch};
use crate::palw_native_resource_v1::{NativeWireReaderV1,NativeWireShapeV1};
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use std::io::{self,Read};
use std::ops::Bound::{Excluded,Included,Unbounded};

const HEADER:usize=1+3*64+4;

/// RFC-0015 §11.2.1. Monetary Award selection alone spends this
/// allowance. The separately funded pre-issuance Final keeps its own
/// signed profile and fixed-width store (RFC-0011).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MonetaryLimits {
    pub(super) capacity: usize,
    scan: Option<usize>,
}

impl MonetaryLimits {
    pub(super) fn for_original(
        budget: DeferredMaturityBudget, depth: u64, genesis: Hash64, open_daa: u64,
    ) -> Result<Self, &'static str> {
        Self::derive(budget, depth, open_daa, crate::pq_accounts::auth_limits::original_boundary(genesis))
    }

    fn derive(
        budget: DeferredMaturityBudget, depth: u64, open_daa: u64, release: Option<u64>,
    ) -> Result<Self, &'static str> {
        let (depth, visits, progress) = budget.bounds(depth)?;
        let storage = Gc2Search::max_refs(progress, budget.max_custody_bytes);
        if release.is_none_or(|from| open_daa < from) {
            return Ok(Self { capacity: storage, scan: None });
        }
        // Keep d final checks free. At most d positive hints survive,
        // so even a full retained list leaves one new row per visit.
        let scan = visits.checked_sub(depth).ok_or("GC2 final gate exceeds original visit budget")?;
        let capacity = storage.min(depth);
        u32::try_from(capacity).map_err(|_| "GC2 confirmation count exceeds wire format")?;
        Ok(Self { capacity, scan: Some(scan) })
    }

    pub(super) fn require_depth(self, confirmation: u32) -> Result<(), &'static str> {
        let required = usize::try_from(confirmation).map_err(|_| "invalid GC2 confirmation depth")?;
        if required == 0 || required > self.capacity {
            return Err("original GC2 custody, progress or visit budget cannot hold the required depth");
        }
        Ok(())
    }

    pub(super) fn page(
        self, search: &Gc2Search, route: &PalwKernelRouteStateV1, history_limit: u32,
    ) -> io::Result<(Vec<Hash64>, Hash64)> {
        let limit = self.page_limit(search.retained_count(), history_limit)?;
        if self.scan.is_none() {
            return search.page(route, limit);
        }
        search.check_position(route)?;
        // A full page may end exactly at the last Work. Detect exhaustion
        // on the next selection instead of looking past the paid rows.
        search.read_page(route, limit, false)
    }

    fn page_limit(self, retained: usize, history_limit: u32) -> io::Result<usize> {
        if retained > self.capacity { return Err(invalid()); }
        let maximum = self.capacity.min(usize::try_from(history_limit).map_err(|_| invalid())?);
        let Some(scan) = self.scan else { return Ok(maximum) };
        // Charge every row before eligibility, duplicate or Court filtering.
        let left = scan.checked_sub(retained).ok_or_else(invalid)?;
        let limit = maximum.min(left);
        if limit == 0 { return Err(invalid()); }
        Ok(limit)
    }
}

#[derive(Clone,borsh::BorshSerialize,borsh::BorshDeserialize,Debug,Eq,PartialEq)]
pub struct Gc2Search {
    version:u8, award:Hash64, profile:Hash64, after:Hash64, retained:Vec<Hash64>,
}
fn invalid()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"invalid selected GC2 confirmation cursor")}
impl Gc2Search {
    pub(super) fn new(award:Hash64,profile:Hash64)->Self{
        Self{version:2,award,profile,after:Hash64::default(),retained:Vec::new()}
    }
    pub(super) fn max_refs(progress:usize,custody:usize)->usize{
        (progress.saturating_sub(HEADER)/64).min(custody.saturating_sub(super::gc2_settlement::extent(0).unwrap())/64)
    }
    pub(super) fn check_extent(raw:&[u8],cap:usize)->io::Result<()>{
        if raw.len()<HEADER || raw.first()!=Some(&2){return Err(invalid())}
        let count=u32::from_le_bytes(raw[HEADER-4..HEADER].try_into().map_err(|_|invalid())?);
        let n=usize::try_from(count).map_err(|_|invalid())?;
        if n>cap || n.checked_mul(64).and_then(|n|n.checked_add(HEADER))!=Some(raw.len()){return Err(invalid())}
        Ok(())
    }
    pub(super) fn open(route:&PalwKernelRouteStateV1,claim:Hash64,award:Hash64,profile:Hash64,cap:usize)->io::Result<Self>{
        let Some(raw)=route.aux.get(&(TABLE,MaturitySearch::key(claim))) else{return Ok(Self::new(award,profile))};
        Self::check_extent(raw,cap)?;
        let value:Self=borsh::from_slice(raw)?;
        if value.award!=award || value.profile!=profile || value.retained.windows(2).any(|w|w[0]>=w[1]){return Err(invalid())}
        Ok(value)
    }
    pub(super) fn scoped(&self,award:Hash64,profile:Hash64,cap:usize)->io::Result<()> {
        if self.version!=2||self.award!=award||self.profile!=profile||self.retained.len()>cap
            ||self.retained.windows(2).any(|w|w[0]>=w[1]) {return Err(invalid())}Ok(())
    }
    // Persisted progress refers to the selected Work table. A local
    // pre-issuance hint can outlive a reorg and is deliberately not checked
    // here. The complete certification rows are verified by validate_snapshot.
    pub(super) fn check_position(&self, route: &PalwKernelRouteStateV1) -> io::Result<()> {
        if self.has_more() {
            let key = [super::super::gc2_certification::WORK, self.after.as_byte_slice()].concat();
            if !route.aux.contains_key(&(TABLE, key)) {
                return Err(invalid());
            }
        }
        Ok(())
    }
    pub fn retained_count(&self)->usize{self.retained.len()}
    pub fn retained_capacity(&self)->usize{self.retained.capacity()}
    pub fn has_more(&self)->bool{self.after!=Hash64::default()}
    pub(super) fn keys(&self)->&[Hash64]{&self.retained}
    pub(super) fn update(&self,after:Hash64,mut keys:Vec<Hash64>)->Self{
        keys.sort_unstable();
        Self{version:2,award:self.award,profile:self.profile,after,retained:keys}
    }
    pub(super) fn page(&self,route:&PalwKernelRouteStateV1,limit:usize)->io::Result<(Vec<Hash64>,Hash64)>{
        self.read_page(route, limit, true)
    }
    fn read_page(&self,route:&PalwKernelRouteStateV1,limit:usize,peek_after_limit:bool)->io::Result<(Vec<Hash64>,Hash64)>{
        let prefix=super::super::gc2_certification::WORK;
        let lower=if self.after==Hash64::default(){Included((TABLE,prefix.to_vec()))}
            else{Excluded((TABLE,[prefix,self.after.as_byte_slice()].concat()))};
        let mut rows=route.aux.range((lower,Unbounded)).take_while(|((t,key),_)|*t==TABLE && key.starts_with(prefix));
        let mut page=Vec::new();
        for _ in 0..limit {
            let Some(((_,key),_))=rows.next() else{return Ok((page,Hash64::default()))};
            page.push(Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_|invalid())?));
        }
        let after=if !peek_after_limit || rows.next().is_some(){*page.last().ok_or_else(invalid)?}else{Hash64::default()};
        Ok((page,after))
    }
    pub(super) fn scan<R:Read>(frame:&mut NativeWireReaderV1<R>)->io::Result<NativeWireShapeV1>{
        frame.skip(3*64)?;
        let n=u64::from(frame.word()?);
        if n.checked_mul(64)!=Some(frame.remaining()){return Err(invalid())}
        frame.skip(frame.remaining())?;
        NativeWireShapeV1{outer_entries:n,collection_entries:n,..Default::default()}.allocation(n,2*std::mem::size_of::<Hash64>())
    }
}

/// Diagnostic only. Neither a retained hint nor a completed scan counts as
/// certification. The native transition reopens every hint on the new edge.
pub(super) fn search_status(
    route: &PalwKernelRouteStateV1, claim: Hash64, award: Hash64, profile: Hash64,
    depth: u64, rules: Option<crate::palw_gc2::profile::MaturityRules>, original: (Hash64, u64),
) -> Result<Option<serde_json::Value>, &'static str> {
    let Some((search, _)) = selected_search(route, claim, award, profile, depth, rules, original)? else { return Ok(None) };
    Ok(Some(serde_json::json!({
        "passFinished": !search.has_more(),
        "afterWork": search.has_more().then_some(search.after),
        "retainedHints": search.retained_count(),
        "protocolProfile": profile,
        "award": award,
    })))
}

pub(super) fn selected_search(
    route: &PalwKernelRouteStateV1, claim: Hash64, award: Hash64, profile: Hash64,
    depth: u64, rules: Option<crate::palw_gc2::profile::MaturityRules>, original: (Hash64, u64),
) -> Result<Option<(Gc2Search, usize)>, &'static str> {
    let Some(rules) = rules else { return Ok(None) };
    let Some(raw) = route.aux.get(&(TABLE, MaturitySearch::key(claim))) else { return Ok(None) };
    let budget = DeferredMaturityBudget {
        max_original_depth: rules.max_original_depth,
        max_custody_bytes: usize::try_from(rules.max_custody_bytes).map_err(|_| "invalid original custody bound")?,
        max_progress_bytes: usize::try_from(rules.max_progress_bytes).map_err(|_| "invalid original progress bound")?,
    };
    let (_, _, bound) = budget.bounds(depth)?;
    if raw.len() > bound { return Err("confirmation search exceeds original bounds"); }
    let (genesis, open_daa) = original;
    let capacity = MonetaryLimits::for_original(budget, depth, genesis, open_daa)?.capacity;
    let search = Gc2Search::open(route, claim, award, profile, capacity)
        .map_err(|_| "invalid confirmation search status")?;
    search.check_position(route).map_err(|_| "missing selected confirmation position")?;
    Ok(Some((search, capacity)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    #[test]
    fn gc2_original_cut_reserves_the_final_gate_and_keeps_legacy_storage_limits() {
        let budget = DeferredMaturityBudget { max_original_depth: 30, max_progress_bytes: 6630, max_custody_bytes: 6986 };
        let derive = |depth, daa, from| MonetaryLimits::derive(budget, depth, daa, from);
        let old = derive(1, 9, Some(10)).unwrap();
        assert_eq!(derive(1, 100, None).unwrap(), old);
        assert_eq!(old.capacity, 2);
        old.require_depth(2).unwrap();
        assert_eq!(old.page_limit(2, 32).unwrap(), 2);
        let active = derive(1, 10, Some(10)).unwrap();
        assert!(active.require_depth(2).is_err());
        active.require_depth(1).unwrap();
        assert!(active.require_depth(0).is_err());
        for depth in 1..=30 {
            let limits = derive(depth, 11, Some(10)).unwrap();
            let (d, visits, _) = budget.bounds(depth).unwrap();
            assert_eq!(limits.capacity, d);
            for retained in 0..=d {
                let next = limits.page_limit(retained, u32::MAX).unwrap();
                assert!(next > 0 && retained + next + d <= visits);
                assert_eq!(limits.page_limit(retained, 1).unwrap(), 1);
            }
            assert_eq!(limits.page_limit(d, 32).unwrap(), 1);
            assert!(limits.page_limit(d + 1, 32).is_err());
            assert!(limits.page_limit(0, 0).is_err());
        }
        assert!(derive(31, 11, Some(10)).is_err());
        assert!(derive(u64::MAX, 11, Some(10)).is_err());
    }

    #[test]
    fn monetary_resume_counts_duplicate_hints_and_never_skips_the_next_row() {
        let h = Hash64::from_u64_word;
        let budget = DeferredMaturityBudget { max_original_depth: 2, max_progress_bytes: 582, max_custody_bytes: 5921 };
        let limits = MonetaryLimits::derive(budget, 2, 10, Some(10)).unwrap();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(77), h(88)), None, Default::default());
        let work = |id| [super::super::super::gc2_certification::WORK, h(id).as_byte_slice()].concat();
        for id in [1, 2, 3, 4] {
            route.aux.insert((TABLE, work(id)), Vec::new());
        }
        let pending = Gc2Search::new(h(8), h(9)).update(h(1), vec![h(2), h(3)]);
        let key = (TABLE, MaturitySearch::key(h(7)));
        route.aux.insert(key.clone(), borsh::to_vec(&pending).unwrap());
        let restored = Gc2Search::open(&route, h(7), h(8), h(9), limits.capacity).unwrap();
        for search in [&pending, &restored] {
            let (keys, after) = limits.page(search, &route, 32).unwrap();
            assert_eq!(keys, vec![h(2)]);
            assert_eq!(after, h(2));
            let next = search.update(after, vec![h(2), h(3)]);
            assert_eq!(limits.page(&next, &route, 32).unwrap(), (vec![h(3)], h(3)));
            let tail = search.update(h(3), vec![h(2), h(3)]);
            assert_eq!(limits.page(&tail, &route, 32).unwrap(), (vec![h(4)], h(4)));
            assert_eq!(tail.page(&route, 1).unwrap(), (vec![h(4)], Hash64::default()));
            let exhausted = search.update(h(4), vec![h(2), h(3)]);
            assert_eq!(limits.page(&exhausted, &route, 32).unwrap(), (Vec::new(), Hash64::default()));
        }
        let extra = pending.update(h(1), vec![h(2), h(3), h(4)]);
        route.aux.insert(key, borsh::to_vec(&extra).unwrap());
        assert!(Gc2Search::open(&route, h(7), h(8), h(9), limits.capacity).is_err());
        assert!(limits.page(&extra, &route, 32).is_err());
        route.aux.remove(&(TABLE, work(1)));
        assert!(limits.page(&restored, &route, 32).is_err());
    }

    #[test]
    fn continues_after_the_last_selected_work_and_wraps_to_later_insertions() {
        let h=Hash64::from_u64_word;
        let route=|ids:&[u64]|{
            let mut r=PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(77),h(88)),None,Default::default());
            for &id in ids {
                let k=[super::super::super::gc2_certification::WORK,h(id).as_byte_slice()].concat();
                r.aux.insert((TABLE,k),Vec::new());
            }
            r
        };
        let original=Gc2Search::new(h(11),h(12));
        let (a,after)=original.page(&route(&[2,4,6]),2).unwrap();
        assert_eq!(a,vec![h(2),h(4)]);
        let next=original.update(after,vec![h(4),h(2)]);
        let r=route(&[1,2,4,6]);
        let (b,after)=next.page(&r,2).unwrap();
        assert_eq!((b,after),(vec![h(6)],Hash64::default()));
        assert_eq!(next.update(after,vec![]).page(&r,2).unwrap().0,vec![h(1),h(2)]);
        let mut r=r;
        let rules=Some(crate::palw_gc2::profile::MaturityRules {
            from_daa:1,max_original_depth:2,max_custody_bytes:5921,max_progress_bytes:582,
        });
        let read_status = |r: &PalwKernelRouteStateV1| search_status(r, h(9), h(11), h(12), 2, rules, (h(77), 0));
        let status = |r: &PalwKernelRouteStateV1| read_status(r).unwrap();
        assert!(status(&r).is_none());
        let k=(TABLE,MaturitySearch::key(h(9)));
        r.aux.insert(k.clone(),borsh::to_vec(&next).unwrap());
        let mut detached = r.clone();
        let after_key = [super::super::super::gc2_certification::WORK, h(4).as_byte_slice()].concat();
        detached.aux.remove(&(TABLE, after_key));
        assert_eq!(read_status(&detached).unwrap_err(), "missing selected confirmation position");
        assert!(next.check_position(&detached).is_err());
        assert!(original.check_position(&detached).is_ok());
        assert_eq!(status(&r).unwrap()["passFinished"],false);
        assert_eq!(status(&r).unwrap()["afterWork"],serde_json::json!(h(4)));
        assert_eq!(Gc2Search::open(&r,h(9),h(11),h(12),2).unwrap(),next);
        assert!(Gc2Search::open(&r,h(9),h(11),h(12),1).is_err());
        assert!(Gc2Search::open(&r,h(9),h(11),h(13),2).is_err());
        let finished=next.update(Hash64::default(),vec![h(4)]);
        r.aux.insert(k.clone(),borsh::to_vec(&finished).unwrap());
        assert_eq!(status(&r).unwrap()["passFinished"],true);
        assert!(status(&r).unwrap()["afterWork"].is_null());
        assert_eq!(status(&r).unwrap()["retainedHints"],1);
        assert!(search_status(&r,h(9),h(11),h(13),2,rules,(h(77),0)).is_err());
        r.aux.get_mut(&k).unwrap()[HEADER-4..HEADER].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Gc2Search::open(&r,h(9),h(11),h(12),usize::MAX).is_err());
    }
}
