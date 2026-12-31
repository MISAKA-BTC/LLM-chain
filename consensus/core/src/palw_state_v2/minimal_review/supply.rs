//! Authenticated initial publication of independently chosen root openings.
//! Only the ordinary paid, supplied Material carrier can mint a probe receipt.
use super::*;
use crate::palw_tb1::panel_material::{MaterialCaseOpened, MaterialPayment, PanelMaterialCase, PublicOpening, REPLY_TAG};
pub(super) const PROBE: &[u8] = b"MinimalReview/v2/supply-probe/";
pub(super) const SUPPLY_ACTIVE: &[u8] = b"MinimalReview/v2/supply-active/";
pub(super) const READY: &[u8] = b"MinimalReview/v2/supply-start/";
#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub(super) struct ProbeRecord {
    pub lease: Hash64,
    pub claim: Hash64,
    pub approval: Hash64,
    pub actor: Hash64,
    pub case: PanelMaterialCase,
    pub opening: Vec<u8>,
    pub payment: MaterialPayment,
    pub reference: MaterialPayment,
    pub accepted: PalwBlockContextV2,
    pub clock_ms: u64,
}
impl ProbeRecord {
    fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/actual-supply-probe/v1", self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct NativeSupplyStartV1 {
    pub version: u16,
    pub lease: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub approval: Hash64,
    pub opened: PalwBlockContextV2,
    pub opened_ms: u64,
    pub probes: Vec<Hash64>,
}
impl NativeSupplyStartV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/authenticated-supply-start/v1", self)
    }
}
fn probe_key(claim: Hash64, actor: Hash64) -> Vec<u8> {
    [PROBE, claim.as_byte_slice(), actor.as_byte_slice()].concat()
}
fn coordinates(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
) -> io::Result<Option<(ReviewRecord, ApprovalRecord, Vec<PublicOpening>)>> {
    let Some(work) = work_from_route(route, claim)? else { return Ok(None) };
    let Some(approval): Option<ApprovalRecord> = read(route, key(APPROVED, claim))? else { return Ok(None) };
    let a: AllocationRecord =
        read(route, key(ALLOCATION, approval.receipt.allocations[1]))?.ok_or_else(|| invalid("supply lost independent Gate C"))?;
    let original =
        super::super::gc2_original_receipt::read_source(route, claim)?.ok_or_else(|| invalid("supply lost Original trees"))?;
    if approval.receipt.claim != claim
        || approval.receipt.original_admission != work.set.source.original_admission
        || a.allocation.role != ReviewRoleV1::GateC
    {
        return Err(invalid("supply changed exact native approval"));
    }
    let positions = crate::palw_minimal_review_v1::supply::probe_coordinates(
        &work.set.policy.supply,
        work.set.source.original_admission,
        a.allocation.randomness.seed,
        original.subject.counts,
    )?;
    Ok(Some((work, approval, positions)))
}
fn bounds(work: &ReviewRecord, approval: &ApprovalRecord) -> io::Result<(u64, u64)> {
    let end = approval
        .clock_ms
        .checked_add(work.set.policy.supply.startup_timeout_ms)
        .ok_or_else(|| invalid("supply timeout overflow"))?
        .min(work.set.original_deadline_ms);
    Ok((approval.clock_ms, end))
}
impl PalwChainStateV2 {
    pub fn minimal_pending_supply_after(&self, after: Option<Hash64>, limit: u32) -> io::Result<Vec<Hash64>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let start = after.map_or_else(|| SUPPLY_ACTIVE.to_vec(), |id| key(SUPPLY_ACTIVE, id));
        for ((table, k), _) in route.aux.range((TABLE, start)..) {
            if *table != TABLE || !k.starts_with(SUPPLY_ACTIVE) {
                break;
            }
            let claim = Hash64::from_bytes(k[SUPPLY_ACTIVE.len()..].try_into().map_err(|_| invalid("invalid pending supply key"))?);
            if after.is_some_and(|a| claim <= a) {
                continue;
            }
            out.push(claim);
            if out.len() >= limit.min(256) as usize {
                break;
            }
        }
        Ok(out)
    }

    pub fn minimal_supply_probe_coordinates(&self, claim: Hash64) -> io::Result<Vec<PublicOpening>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        if route.aux.contains_key(&(TABLE, key(READY, claim)))
            || self.minimal_work_fault(claim)?.is_some()
            || self.minimal_failed_review(claim)?.is_some()
        {
            return Ok(Vec::new());
        }
        let Some((work, approval, positions)) = coordinates(route, claim)? else { return Ok(Vec::new()) };
        let Some(window) = self.fast_court_window(claim)? else { return Ok(Vec::new()) };
        let (start, end) = bounds(&work, &approval)?;
        if window.selected_ms < start || window.selected_ms >= end || window.terminal {
            return Ok(Vec::new());
        }
        Ok(positions.into_iter().filter(|p| !route.aux.contains_key(&(TABLE, probe_key(claim, p.key(claim))))).collect())
    }
    pub(crate) fn minimal_supply_accepts_open(&self, open: &MaterialCaseOpened) -> io::Result<bool> {
        if self.fast_public_window(open.original)?.is_some() {
            return Ok(false);
        }
        let Some((bytes, _)) = &open.supplied else { return Ok(false) };
        if !open.additional.is_empty() || !open.retain || !open.funded_capacity_notice() {
            return Ok(false);
        }
        let Some(work) = self.minimal_work_record(open.original)? else { return Ok(false) };
        let p = &work.set.policy.supply;
        let total = open
            .payment
            .ok_or_else(|| invalid("supply fee missing"))?
            .fee
            .checked_add(open.reference_payment.ok_or_else(|| invalid("supply reference fee missing"))?.fee)
            .ok_or_else(|| invalid("supply fees overflow"))?;
        if bytes.len() as u64 > p.max_probe_bytes || total > p.max_probe_fee_sompi {
            return Ok(false);
        }
        Ok(self
            .minimal_supply_probe_coordinates(open.original)?
            .iter()
            .any(|pos| pos.key(open.original) == open.actor && open.case.public_position(open.original, open.actor) == Some(*pos)))
    }
}
fn payment_equal(a: &MaterialPayment, b: &MaterialPayment) -> bool {
    a.transaction == b.transaction && a.input == b.input && a.payer == b.payer && a.fee == b.fee
}
pub(super) fn check_probe(route: &PalwKernelRouteStateV1, row: &ProbeRecord) -> io::Result<()> {
    let (work, approval, positions) =
        coordinates(route, row.claim)?.ok_or_else(|| invalid("supply probe precedes native approvals"))?;
    let original =
        super::super::gc2_original_receipt::read_source(route, row.claim)?.ok_or_else(|| invalid("supply probe lost Original"))?;
    let position =
        positions.into_iter().find(|p| p.key(row.claim) == row.actor).ok_or_else(|| invalid("unselected startup coordinate"))?;
    let slot = position.tree as usize - 1;
    let (start, end) = bounds(&work, &approval)?;
    let p = work.set.policy.supply;
    let payload = [REPLY_TAG.as_slice(), row.actor.as_byte_slice(), &row.opening].concat();
    if row.accepted.block == Hash64::default()
        || row.lease != work.lease
        || row.approval != approval.receipt.id()
        || row.case.request != row.accepted.block
        || row.case.pending
        || row.case.attempt != crate::palw_gc2::container_attempt_label(original.subject.attempt)
        || row.case.root != original.subject.roots[slot]
        || row.case.count != original.subject.counts[slot]
        || row.case.index != position.index
        || row.clock_ms < start
        || row.clock_ms >= end
        || row.accepted.blue_score <= approval.receipt.accepted.blue_score
        || row.opening.len() as u64 > p.max_probe_bytes
        || row.payment.fee == 0
        || row.reference.fee == 0
        || row.payment.input == row.reference.input
        || row.payment.transaction == row.reference.transaction
        || row.payment.fee.checked_add(row.reference.fee).is_none_or(|f| f > p.max_probe_fee_sompi)
        || row.case.check_public_reply(row.claim, row.actor, Some(original.work.model_descriptor), &payload).is_none()
        || !super::super::court6h::startup_material_receipt_matches(route, row.claim, row.actor, row.accepted.block, row.clock_ms)?
    {
        return Err(invalid("startup receipt lacks actual selected opening, exact native payments or service receipt"));
    }
    for (prefix, payment) in [(b"G14MPAY1".as_slice(), &row.payment), (b"G14RFee1".as_slice(), &row.reference)] {
        let actual: MaterialPayment =
            read(route, key(prefix, row.accepted.block))?.ok_or_else(|| invalid("supply lost native payment receipt"))?;
        if !payment_equal(&actual, payment) {
            return Err(invalid("supply payment differs from actual UTXO acceptance"));
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn record_probe(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    open: &MaterialCaseOpened,
) -> Result<(), PalwStateV2Error> {
    if !b.state.minimal_supply_accepts_open(open).map_err(|_| INVALID)? {
        return Err(INVALID);
    }
    let work = b.state.minimal_work_record(open.original).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let approval = b.state.verified_minimal_approval(open.original).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let clock = b.state.fast_court_window(open.original).map_err(|_| INVALID)?.ok_or(INVALID)?.selected_ms;
    let mut case = open.case.clone();
    case.pending = false;
    let row = ProbeRecord {
        lease: work.lease,
        claim: open.original,
        approval: approval.receipt().id(),
        actor: open.actor,
        case,
        opening: open.supplied.as_ref().ok_or(INVALID)?.0.clone(),
        payment: open.payment.ok_or(INVALID)?,
        reference: open.reference_payment.ok_or(INVALID)?,
        accepted: *point,
        clock_ms: clock,
    };
    check_probe(b.state.kernel_route.as_ref().ok_or(INVALID)?, &row).map_err(|_| INVALID)?;
    write(b, work.lease, probe_key(open.original, open.actor), Some(&row))?;
    let route = b.state.kernel_route.as_ref().ok_or(INVALID)?;
    let (_, _, positions) = coordinates(route, open.original).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let mut probes = Vec::new();
    for position in positions {
        let Some(probe): Option<ProbeRecord> =
            read(route, probe_key(open.original, position.key(open.original))).map_err(|_| INVALID)?
        else {
            return Ok(());
        };
        check_probe(route, &probe).map_err(|_| INVALID)?;
        probes.push(probe.id());
    }
    let ready = NativeSupplyStartV1 {
        version: VERSION,
        lease: work.lease,
        claim: open.original,
        original_block: work.set.source.original_block,
        approval: approval.receipt().id(),
        opened: *point,
        opened_ms: clock,
        probes,
    };
    write(b, work.lease, key(READY, open.original), Some(&ready))?;
    write::<Hash64>(b, work.lease, key(SUPPLY_ACTIVE, open.original), None)?;
    super::super::court6h::open_native_supply_window(b, point, &ready)
}
pub(in crate::palw_state_v2) fn authenticated_supply_from_route(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
) -> io::Result<Option<NativeSupplyStartV1>> {
    let Some(row): Option<NativeSupplyStartV1> = read(route, key(READY, claim))? else { return Ok(None) };
    let (work, approval, positions) = coordinates(route, claim)?.ok_or_else(|| invalid("supply start lost its exact approval"))?;
    let mut ids = Vec::new();
    let mut latest = 0u64;
    let mut last_block = false;
    for position in positions {
        let p: ProbeRecord =
            read(route, probe_key(claim, position.key(claim)))?.ok_or_else(|| invalid("supply start omits a selected root probe"))?;
        check_probe(route, &p)?;
        ids.push(p.id());
        latest = latest.max(p.clock_ms);
        last_block |= p.accepted == row.opened;
        if p.accepted.blue_score > row.opened.blue_score {
            return Err(invalid("supply start predates actual publication"));
        }
    }
    if row.version != VERSION
        || row.claim != claim
        || row.lease != work.lease
        || row.approval != approval.receipt.id()
        || row.original_block != work.set.source.original_block
        || row.probes != ids
        || row.opened_ms != latest
        || !last_block
    {
        return Err(invalid("supply start differs from all actual probe receipts"));
    }
    Ok(Some(row))
}
pub(in crate::palw_state_v2) fn authenticated_startup_probe(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    actor: Hash64,
) -> io::Result<Option<(u64, u64)>> {
    let Some(row): Option<ProbeRecord> = read(route, probe_key(claim, actor))? else { return Ok(None) };
    check_probe(route, &row)?;
    Ok(Some((row.clock_ms, row.clock_ms)))
}
pub(super) fn row_owner(k: &[u8], raw: &[u8]) -> io::Result<Option<Hash64>> {
    if k.starts_with(SUPPLY_ACTIVE) {
        Ok(Some(borsh::from_slice::<Hash64>(raw)?))
    } else if k.starts_with(PROBE) {
        Ok(Some(borsh::from_slice::<ProbeRecord>(raw)?.lease))
    } else if k.starts_with(READY) {
        Ok(Some(borsh::from_slice::<NativeSupplyStartV1>(raw)?.lease))
    } else {
        Ok(None)
    }
}
pub(super) fn scan<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if k.strip_prefix(SUPPLY_ACTIVE).is_some_and(|s| s.len() == 64) {
        Some(Hash64::scan_native_wire_v1(r))
    } else if k.strip_prefix(PROBE).is_some_and(|s| s.len() == 128) {
        Some(ProbeRecord::scan_native_wire_v1(r))
    } else if k.strip_prefix(READY).is_some_and(|s| s.len() == 64) {
        Some(NativeSupplyStartV1::scan_native_wire_v1(r))
    } else {
        None
    }
}
pub(super) fn validate_row(route: &PalwKernelRouteStateV1, k: &[u8], raw: &[u8]) -> io::Result<bool> {
    if k.starts_with(SUPPLY_ACTIVE) {
        let claim = Hash64::from_bytes(k[SUPPLY_ACTIVE.len()..].try_into().map_err(|_| invalid("invalid pending supply key"))?);
        let work = work_from_route(route, claim)?.ok_or_else(|| invalid("pending supply lost Original"))?;
        if borsh::from_slice::<Hash64>(raw)? != work.lease
            || approval_from_route(route, claim)?.is_none()
            || read::<NativeSupplyStartV1>(route, key(READY, claim))?.is_some()
            || route.aux.contains_key(&(TABLE, key(fault::FAULT, claim)))
            || route.aux.contains_key(&(TABLE, key(failure::FAILED, claim)))
        {
            return Err(invalid("pending supply lost active exact approval"));
        }
        Ok(true)
    } else if k.starts_with(PROBE) {
        let row: ProbeRecord = borsh::from_slice(raw)?;
        if k != probe_key(row.claim, row.actor) {
            return Err(invalid("supply probe row key changed"));
        }
        check_probe(route, &row)?;
        Ok(true)
    } else if k.starts_with(READY) {
        let row: NativeSupplyStartV1 = borsh::from_slice(raw)?;
        if k != key(READY, row.claim) {
            return Err(invalid("supply start row key changed"));
        }
        authenticated_supply_from_route(route, row.claim)?.ok_or_else(|| invalid("missing native supply"))?;
        Ok(true)
    } else {
        Ok(false)
    }
}
pub(super) fn check_new(k: &[u8], raw: &[u8], point: PalwBlockContextV2) -> io::Result<()> {
    if k.starts_with(PROBE) && borsh::from_slice::<ProbeRecord>(raw)?.accepted != point {
        return Err(invalid("supply probe accepting block changed"));
    }
    if k.starts_with(READY) && borsh::from_slice::<NativeSupplyStartV1>(raw)?.opened != point {
        return Err(invalid("supply start accepting block changed"));
    }
    Ok(())
}
crate::palw_native_resource_v1::native_struct!(ProbeRecord;lease,claim,approval,actor,case,opening,payment,reference,accepted,clock_ms);
crate::palw_native_resource_v1::wire::wire_struct!(ProbeRecord;Hash64,Hash64,Hash64,Hash64,PanelMaterialCase,Vec<u8>,MaterialPayment,MaterialPayment,PalwBlockContextV2,u64);
crate::palw_native_resource_v1::native_struct!(NativeSupplyStartV1;version,lease,claim,original_block,approval,opened,opened_ms,probes);
crate::palw_native_resource_v1::wire::wire_struct!(NativeSupplyStartV1;u16,Hash64,Hash64,Hash64,Hash64,PalwBlockContextV2,u64,Vec<Hash64>);
