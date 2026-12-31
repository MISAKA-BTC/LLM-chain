//! Selected acceptance coordinates retained in the PALW delta and pruning checkpoint.
use super::*;
use crate::{acceptance_data::AcceptanceData, block::BlockTransactionsV3, tx::Transaction};
use std::io;

pub(crate) const POINT: &[u8] = b"EXEC/acceptance/v1/";
pub(crate) const SLOT: &[u8] = b"EXEC/acceptance-slot/v1/";
pub(crate) const NEXT: &[u8] = b"EXEC/acceptance-next/v1";

pub(super) const PLAN: &[u8] = b"EXEC/approved-plan/v1/";

pub(crate) const FRAME_BYTES: u32 = 13; // option, accepted count, vector count
pub(crate) const ROW_BYTES: u64 = 136; // source, index, transaction id, payload length
const PLAN_FRAME: u32 = 16; // tag and selected blue score

pub type PayloadRow = (Hash64, u32, Hash64, Vec<u8>);

/// The count includes every accepted transaction, also when the projection contains no packets.
#[derive(borsh::BorshDeserialize, borsh::BorshSerialize)]
pub struct ScheduleAcceptance {
    pub entries: u64,
    pub rows: Vec<PayloadRow>,
}

/// An oversized interval has no retained opening. It can still carry regular transactions and Court remedies.
pub fn capture(
    accepted: &AcceptanceData,
    limit: u32,
    body: impl FnMut(Hash64) -> io::Result<BlockTransactionsV3>,
) -> io::Result<Vec<u8>> {
    capture_filtered(accepted, limit, body, |payload| !payload.starts_with(b"TB1SPL01"))
}

pub fn capture_plan(
    accepted: &AcceptanceData,
    blue: u64,
    limit: u32,
    body: impl FnMut(Hash64) -> io::Result<BlockTransactionsV3>,
) -> io::Result<Vec<u8>> {
    let usable = limit.checked_sub(PLAN_FRAME).ok_or_else(|| io::Error::other("insufficient SCHEDULE plan metadata stock"))?;
    let records = capture_filtered(accepted, usable, body, |payload| payload.starts_with(b"TB1SPL01"))?;
    Ok([b"TB1SAP01".as_slice(), &blue.to_be_bytes(), &records].concat())
}

pub(super) fn plan_record(raw: &[u8]) -> io::Result<(Option<u64>, &[u8])> {
    if let Some(data) = raw.strip_prefix(b"TB1SAP01") {
        let (blue, payload) =
            data.split_at_checked(8).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "truncated plan score"))?;
        return Ok((Some(u64::from_be_bytes(blue.try_into().unwrap())), payload));
    }
    Ok((None, raw))
}

fn capture_filtered(
    accepted: &AcceptanceData,
    limit: u32,
    mut body: impl FnMut(Hash64) -> io::Result<BlockTransactionsV3>,
    include: impl Fn(&[u8]) -> bool,
) -> io::Result<Vec<u8>> {
    let mut remaining =
        u64::from(limit).checked_sub(u64::from(FRAME_BYTES)).ok_or_else(|| io::Error::other("insufficient SCHEDULE history row"))?;
    let mut projection = ScheduleAcceptance { entries: 0, rows: Vec::new() };
    for group in accepted {
        projection.entries = projection
            .entries
            .checked_add(group.accepted_transactions.len() as u64)
            .ok_or_else(|| io::Error::other("SCHEDULE acceptance count overflow"))?;
        if group.accepted_transactions.iter().all(|entry| entry.index_within_block == 0) {
            continue;
        }
        let txs = body(group.block_hash)?;
        for entry in &group.accepted_transactions {
            let tx = txs
                .get(entry.index_within_block as usize)
                .filter(|tx| tx.id() == entry.transaction_id)
                .ok_or_else(|| io::Error::other("SCHEDULE native acceptance differs from source body"))?;
            if !is_packet(tx) || !include(&tx.payload) {
                continue;
            }
            let Some(left) = remaining.checked_sub(ROW_BYTES + tx.payload.len() as u64) else {
                return Ok(vec![0]);
            };
            remaining = left;
            projection.rows.push((group.block_hash, entry.index_within_block, tx.id(), tx.payload.clone()));
        }
    }
    borsh::to_vec(&Some(projection))
}

fn is_packet(tx: &Transaction) -> bool {
    tx.subnetwork_id == crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE && !tx.inputs.is_empty() && is_retained_payload(&tx.payload)
}

pub(super) fn is_retained_payload(payload: &[u8]) -> bool {
    [b"TB1SPL01", b"TB1VSP01", b"TB1RDY01", b"TB1SFS01", b"TB1REL01"].iter().any(|tag| payload.starts_with(tag.as_slice()))
}

impl SchedulePolicy {
    pub fn plan_history_limit(&self) -> Option<u32> {
        let overhead = (PLAN.len() + 64 + 1) as u64;
        let remaining = self.schedule_partition.0[5].checked_sub(self.history_stock_bytes()?)?.checked_sub(overhead)?;
        let limit = u32::try_from(remaining).unwrap_or(u32::MAX);
        (limit >= PLAN_FRAME + FRAME_BYTES).then_some(limit)
    }

    /// Two lookup keys and the block reference per ring entry, plus its shared cursor.
    pub fn history_stock_bytes(&self) -> Option<u64> {
        if self.history_blocks == 0 || self.history_bytes_per_block < FRAME_BYTES {
            return None;
        }
        let per_block = u64::from(self.history_bytes_per_block) + (POINT.len() + 64 + SLOT.len() + 4 + 64 + 2) as u64;
        per_block
            .checked_mul(self.history_blocks.into())?
            .checked_add((NEXT.len() + 1 + 4) as u64)?
            .checked_add(super::tx_budget::stock(self)?)
    }
}

impl PalwChainStateV2 {
    /// Older reservations keep their full original stock. Allocate the
    /// SCHEDULE partition only once they fit in the adopted remainder.
    pub fn can_record_schedule_history(&self, policy: &SchedulePolicy) -> io::Result<bool> {
        use crate::palw_tb1::stage_capacity;
        if self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, NEXT.to_vec()))) {
            return Ok(true);
        }
        if self.last_point().is_none() {
            return Ok(false);
        }
        let Some(remaining) = stage_capacity::TESTNET12_INITIAL_POLICY.partition.subtract(policy.schedule_partition) else {
            return Ok(false);
        };
        stage_capacity::existing_duties_fit(self, remaining)
    }
    pub fn has_schedule_anchor(&self, anchor: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, key(PLAN, anchor))))
    }
    pub fn retained_schedule_plans(&self, anchor: Hash64) -> io::Result<Option<ScheduleAcceptance>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(PLAN, anchor)))) else { return Ok(None) };
        let projection: Option<ScheduleAcceptance> = borsh::from_slice(plan_record(raw)?.1)?;
        projection
            .map(Some)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "approved SCHEDULE plans exceeded their reserved stock"))
    }
    pub fn schedule_plan_blue_at(&self, parent: Hash64, anchor: Hash64) -> io::Result<Option<u64>> {
        if self.last_point().is_none_or(|p| p.block != parent) {
            return Ok(None);
        }
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(PLAN, anchor)))) else { return Ok(None) };
        Ok(plan_record(raw)?.0)
    }
    pub fn retained_schedule_acceptance(&self, block: Hash64) -> io::Result<Option<ScheduleAcceptance>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, key(POINT, block))) else { return Ok(None) };
        let projection: Option<ScheduleAcceptance> = borsh::from_slice(raw)?;
        projection
            .map(Some)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "SCHEDULE acceptance exceeded the reserved opening"))
    }
}

pub(super) fn retain(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    block: Hash64,
    policy: &SchedulePolicy,
) -> Result<(), PalwStateV2Error> {
    let invalid = PalwStateV2Error::DeltaMismatch("invalid SCHEDULE acceptance history ring");
    if !parent.can_record_schedule_history(policy).map_err(|_| {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
        )
    })? {
        return if b.extras.schedule_acceptance.is_none()
            && b.extras.schedule_plan_acceptance.is_none()
            && b.extras.schedule_checkpoints.is_empty()
        {
            Ok(())
        } else {
            Err(invalid)
        };
    }
    let raw = b.extras.schedule_acceptance.as_ref().ok_or_else(|| {
        PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
        )
    })?;
    if policy.history_stock_bytes().is_none() || raw.len() > policy.history_bytes_per_block as usize {
        return Err(invalid);
    }
    if let Some(plans) = b.extras.schedule_plan_acceptance.as_ref() {
        if policy.plan_history_limit().is_none_or(|n| plans.len() > n as usize) || b.state.has_schedule_anchor(policy.plan_anchor) {
            return Err(invalid);
        }
        b.write_kernel_row(TABLE, key(PLAN, policy.plan_anchor), Some(plans.clone()))?;
    }
    for verified in &b.extras.schedule_checkpoints {
        let (key, value) = verified.record(parent.last_point().ok_or(invalid.clone())?.block, block).ok_or(invalid.clone())?;
        if b.state.kernel_route.as_ref().is_none_or(|r| r.aux.contains_key(&(TABLE, key.to_vec()))) {
            return Err(invalid.clone());
        }
        b.write_kernel_row(TABLE, key.to_vec(), Some(value.to_vec()))?;
    }
    let route = b.state.kernel_route.as_ref().ok_or(invalid.clone())?;
    let slot: u32 =
        route.aux.get(&(TABLE, NEXT.to_vec())).map(|v| borsh::from_slice(v)).transpose().map_err(|_| invalid.clone())?.unwrap_or(0);
    if slot >= policy.history_blocks {
        return Err(invalid);
    }
    let index = [SLOT, &slot.to_be_bytes()].concat();
    if let Some(raw) = route.aux.get(&(TABLE, index.clone())) {
        let previous = borsh::from_slice(raw).map_err(|_| invalid.clone())?;
        if !route.aux.contains_key(&(TABLE, key(POINT, previous))) {
            return Err(invalid);
        }
        b.write_kernel_row(TABLE, key(POINT, previous), None)?;
    }
    b.write_kernel_row(TABLE, key(POINT, block), Some(raw.clone()))?;
    b.write_kernel_row_encoded_v1(TABLE, &index, Some(&block))?;
    b.write_kernel_row_encoded_v1(TABLE, NEXT, Some(&((slot + 1) % policy.history_blocks)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData};
    use crate::tx::{TransactionInput, TransactionOutpoint};

    #[test]
    fn projection_preserves_native_positions_and_ignores_unaccepted_body_entries() {
        let block = Hash64::from_u64_word(1);
        let mut tx = Transaction::default();
        tx.subnetwork_id = crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
        tx.inputs.push(TransactionInput::new(TransactionOutpoint::new(block, 0), vec![], 0, 0));
        tx.payload = b"TB1VSP01".to_vec();
        tx.finalize();
        let mut sibling = tx.clone();
        sibling.payload = b"TB1RDY01".to_vec();
        sibling.finalize();
        let txs: BlockTransactionsV3 = vec![Transaction::default(), sibling, tx.clone()].into();
        let mut accepted = vec![MergesetBlockAcceptanceData {
            block_hash: block,
            accepted_transactions: vec![AcceptedTxEntry { index_within_block: 2, transaction_id: tx.id() }],
        }];
        let capture_at = |accepted: &AcceptanceData, limit| capture(accepted, limit, |_| Ok(txs.clone()));
        let exact = 13 + 136 + tx.payload.len() as u32;
        let bytes = capture_at(&accepted, exact).unwrap();
        let view = borsh::from_slice::<Option<ScheduleAcceptance>>(&bytes).unwrap().unwrap();
        assert_eq!(view.entries, 1);
        assert_eq!(view.rows, vec![(block, 2, tx.id(), tx.payload.clone())]);
        assert_eq!(capture_at(&accepted, exact - 1).unwrap(), vec![0]);
        accepted[0].accepted_transactions[0].index_within_block = 1;
        assert!(capture_at(&accepted, exact).is_err());
    }
}
