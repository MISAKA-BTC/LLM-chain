//! Bounded discovery of eligible work from selected native receipts. A cursor
//! is only a search hint. Every saved work is proved on the new candidate's
//! SecurityParent path before it can create a monetary receipt.
use super::{*, maturity_progress::MaturitySearch};
use crate::palw_native_resource_v1::{NativeWireReaderV1,NativeWireShapeV1};
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use std::io::{self,Read};
use std::ops::Bound::{Excluded,Included,Unbounded};

const HEADER:usize=1+3*64+4;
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
    pub(super) fn open(route:&PalwKernelRouteStateV1,claim:Hash64,award:Hash64,profile:Hash64,cap:usize)->io::Result<Self>{
        let Some(raw)=route.aux.get(&(TABLE,MaturitySearch::key(claim))) else{return Ok(Self::new(award,profile))};
        if raw.len()<HEADER || raw.first()!=Some(&2){return Err(invalid())}
        let n=u32::from_le_bytes(raw[HEADER-4..HEADER].try_into().map_err(|_|invalid())?) as usize;
        if n>cap || n.checked_mul(64).and_then(|n|n.checked_add(HEADER))!=Some(raw.len()){return Err(invalid())}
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
        let prefix=super::super::gc2_certification::WORK;
        let lower=if self.after==Hash64::default(){Included((TABLE,prefix.to_vec()))}
            else{Excluded((TABLE,[prefix,self.after.as_byte_slice()].concat()))};
        let mut rows=route.aux.range((lower,Unbounded)).take_while(|((t,key),_)|*t==TABLE && key.starts_with(prefix));
        let mut page=Vec::new();
        for _ in 0..limit {
            let Some(((_,key),_))=rows.next() else{return Ok((page,Hash64::default()))};
            page.push(Hash64::from_bytes(key[prefix.len()..].try_into().map_err(|_|invalid())?));
        }
        let after=if rows.next().is_some(){*page.last().ok_or_else(invalid)?}else{Hash64::default()};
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
    depth: u64, rules: Option<crate::palw_gc2::profile::MaturityRules>,
) -> Result<Option<serde_json::Value>, &'static str> {
    let Some((search, _)) = selected_search(route, claim, award, profile, depth, rules)? else { return Ok(None) };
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
    depth: u64, rules: Option<crate::palw_gc2::profile::MaturityRules>,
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
    let capacity = Gc2Search::max_refs(bound, budget.max_custody_bytes);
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
        let read_status = |r: &PalwKernelRouteStateV1| search_status(r, h(9), h(11), h(12), 2, rules);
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
        assert!(search_status(&r,h(9),h(11),h(13),2,rules).is_err());
        r.aux.get_mut(&k).unwrap()[HEADER-4..HEADER].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Gc2Search::open(&r,h(9),h(11),h(12),usize::MAX).is_err());
    }
}
