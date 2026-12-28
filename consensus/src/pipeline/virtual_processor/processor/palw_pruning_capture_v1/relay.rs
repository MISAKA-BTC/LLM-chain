//! Non-archival, periodic relay payload retirement. Never use a pending
//! pruning point, an optimistic sink or the wall clock as the release cut.
use super::*;
use crate::model::stores::palw_state_v2::funding_relay::retire::Resume;
use kaspa_database::prelude::StoreResult;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct RelayCut {
    point: BlockHash,
    root: Hash64,
    epoch: u64,
    checkpoint: BlockHash,
    daa: u64,
}

impl VirtualStateProcessor {
    pub(crate) fn gc_expired_relay_page_v2(&self, cursor: &mut Resume) -> StoreResult<bool> {
        let Some(params) = self.palw_state_params_v2.as_ref() else { return Ok(false) };
        if self.palw_positive_assignment_params_v2.is_none() {
            return Ok(false);
        }
        let capture = |palw: &DbPalwStateV2Store, point, checkpoint, epoch| -> StoreResult<Option<RelayCut>> {
            if checkpoint == self.genesis.hash || point == self.genesis.hash {
                return Ok(None);
            }
            let Some((block, root)) = palw.pruning_snapshot_key()? else { return Ok(None) };
            if block != point {
                return Ok(None);
            }
            let daa = self.headers_store.get_daa_score(checkpoint)?;
            Ok(Some(RelayCut { point, root, epoch, checkpoint, daa }))
        };
        let Some((cut, detached)) = self
            .with_material_gc_v1(|palw, point, checkpoint, epoch| {
                Ok(capture(palw, point, checkpoint, epoch)?.map(|cut| (cut, (*palw).clone())))
            })?
            .flatten()
        else {
            return Ok(false);
        };
        let Some(served) = detached.load_pruning_snapshot_carriage_cached(params, cut.point)? else { return Ok(false) };
        if served.last_point.as_ref().is_none_or(|last| last.block != cut.point || last.daa_score < cut.daa) {
            return Ok(false);
        }
        let Some(page) = detached.plan_relay_retirement_v2(&served, cut.daa, *cursor)? else {
            *cursor = None;
            return Ok(false);
        };
        if !page.empty() {
            if !detached.relay_snapshot_matches_v2(&served)? {
                return Err(StoreError::LocalResourceUnavailable("relay GC snapshot must be revalidated".into()));
            }
            let Some(Some(count)) = self.with_material_gc_v1(|palw, point, checkpoint, epoch| {
                if capture(palw, point, checkpoint, epoch)? != Some(cut) {
                    return Ok(None);
                }
                palw.retire_relay_page_v2(&page).map(Some)
            })?
            else {
                return Ok(false);
            };
            debug!("PALW relay GC: checkpoint={} checkpoint_daa={} raw_records={count}", cut.checkpoint, cut.daa);
        }
        *cursor = page.next;
        Ok(cursor.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relay_retirement_rechecks_the_same_import_root_and_retention_checkpoint() {
        let cut = RelayCut {
            point: BlockHash::from_u64_word(2),
            root: Hash64::from_bytes([3; 64]),
            epoch: 4,
            checkpoint: BlockHash::from_u64_word(1),
            daa: 5,
        };
        assert_ne!(cut, RelayCut { point: cut.checkpoint, ..cut });
        assert_ne!(cut, RelayCut { epoch: 6, ..cut });
        assert_ne!(cut, RelayCut { checkpoint: cut.point, ..cut });
        assert_ne!(cut, RelayCut { root: Hash64::from_bytes([4; 64]), ..cut });
        assert_ne!(cut, RelayCut { daa: 6, ..cut });
    }
}
