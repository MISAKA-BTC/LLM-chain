//! Verify and journal a single original stage proposal. The provisional row
//! holds no money. Only ordinary acceptance may create a paid receipt or move
//! an original budget's lock to the transaction's actual sponsor change.
use super::{
    Gc2DealerContext, VerifiedGc2DealerStageAcceptanceV1, VerifiedGc2DealerStageV1, invalid, payment::*, record::key,
    stage_funding::sponsor_balance,
};
use crate::{
    Hash64,
    config::params::Params,
    hashing::tx::hash,
    palw_native_carriage_v22::NativeCarriageMassParamsV22,
    palw_state_v2::{
        PalwBlockContextV2, PalwBondKeyV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder,
        gc2_dealer_lifecycle::{conditional, plan2::CONDITIONAL_VERSION},
        gc2_shared_calendar::{fee_lock_key, verify_fee_lock},
        qf1_terminal_court::TABLE,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry, VerifiableTransaction},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

pub(in crate::palw_state_v2) const PENDING: &[u8] = b"gc2/dealer-stage-pending/v3/";
#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(in crate::palw_state_v2) struct StageOpening {
    version: u16,
    profile: Hash64,
    event: Hash64,
    slot: Hash64,
    reservation: Hash64,
    budget: Hash64,
    tx: Hash64,
    tx_hash: Hash64,
    source: PalwBlockContextV2,
    stage: u8,
    unit: u16,
    fee: u64,
    entries: Hash64,
    previous: Option<Hash64>,
}
impl StageOpening {
    pub(super) fn belongs_to(&self, event: Hash64, transaction: Hash64) -> bool {
        self.event == event && self.tx == transaction
    }
    pub(super) fn check_snapshot(
        &self,
        route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
        reservation: Hash64,
    ) -> io::Result<()> {
        if self.version != CONDITIONAL_VERSION
            || self.reservation != reservation
            || self.stage >= 7
            || self.fee == 0
            || [
                self.profile,
                self.event,
                self.slot,
                self.reservation,
                self.budget,
                self.tx,
                self.tx_hash,
                self.entries,
                self.source.block,
            ]
            .contains(&Hash64::default())
            || route.aux.contains_key(&(TABLE, key(PAID, self.tx)))
        {
            return Err(invalid("invalid GC2 provisional payment scope"));
        }
        let e = super::economic_snapshot::event(route, self.event)?;
        if e.profile != self.profile
            || e.slot != self.slot
            || e.reservation != reservation
            || e.transaction != self.tx
            || e.point != self.source
            || e.stage != self.stage
        {
            return Err(invalid("GC2 provisional transfer differs from its source"));
        }
        let cursor =
            route.aux.get(&(TABLE, key(CURSOR, reservation))).map(|bytes| borsh::from_slice::<BudgetCursor>(bytes)).transpose()?;
        if self.previous != cursor.as_ref().and_then(|c| c.last)
            || self.unit != cursor.as_ref().map_or(0, |c| c.units[usize::from(self.stage)])
        {
            return Err(invalid("GC2 provisional transfer changes the preceding budget cursor"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedGc2StageTransfer {
    opening: StageOpening,
    coins:
        std::sync::Arc<crate::palw_native_resource_v1::NativeRetainedV1<(Vec<TransactionOutpoint>, Vec<(TransactionOutpoint, u64)>)>>,
}
impl VerifiedGc2StageTransfer {
    pub fn matches(&self, tx: &Transaction, entries: &[UtxoEntry]) -> bool {
        tx.id_is_current()
            && tx.id() == self.opening.tx
            && hash(tx) == self.opening.tx_hash
            && tx.inputs.len() == entries.len()
            && entry_hash(entries.iter()).ok() == Some(self.opening.entries)
    }
    pub fn permits_input(&self, point: TransactionOutpoint) -> bool {
        self.coins.0.contains(&point)
    }
    pub fn change(&self) -> impl Iterator<Item = TransactionOutpoint> + '_ {
        self.coins.1.iter().map(|(point, _)| *point)
    }
    pub fn transaction_id(&self) -> Hash64 {
        self.opening.tx
    }
    pub fn event_id(&self) -> Hash64 {
        self.opening.event
    }
}
// Stream the fixed canonical UTXO entries. No copy of a complete native
// entry list or candidate transaction is serialized into temporary storage.
fn entry_hash<'a>(entries: impl ExactSizeIterator<Item = &'a UtxoEntry>) -> io::Result<Hash64> {
    struct Sink(Sha3_512);
    impl io::Write for Sink {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.update(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut sink = Sink(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/TB1/stage-utxos/v3")
            .chain_update(u32::try_from(entries.len()).map_err(|_| invalid("GC2 input count overflow"))?.to_le_bytes()),
    );
    for entry in entries {
        BorshSerialize::serialize(entry, &mut sink)?;
    }
    Ok(Hash64::from_bytes(sink.0.finalize().into()))
}
pub(super) fn pending(state: &PalwChainStateV2, reservation: Hash64) -> io::Result<Option<StageOpening>> {
    let Some(route) = &state.kernel_route else { return Ok(None) };
    route
        .aux
        .get(&(TABLE, key(PENDING, reservation)))
        .map(|bytes| {
            let row: StageOpening = borsh::from_slice(bytes)?;
            if row.version != CONDITIONAL_VERSION || row.reservation != reservation || row.stage >= 7 || row.fee == 0 {
                return Err(invalid("invalid GC2 pending transfer opening"));
            }
            Ok(row)
        })
        .transpose()
}
impl PalwChainStateV2 {
    /// A cheap rooted lookup before opening history. An unpaid proposal is
    /// scoped to one original source and one transaction within that block.
    pub fn gc2_pending_stage_transaction(&self, block: Hash64) -> io::Result<Option<Hash64>> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, key(super::record::BLOCK_PREFIX, block))) else { return Ok(None) };
        let id = Hash64::from_bytes(raw.as_slice().try_into().map_err(|_| invalid("invalid GC2 source index width"))?);
        let e = super::record::read_event(self, id)?.ok_or_else(|| invalid("GC2 indexed source event is missing"))?;
        if e.point.block != block {
            return Err(invalid("GC2 source index changes its source block"));
        }
        Ok(pending(self, e.reservation)?.filter(|p| p.event == e.event && p.tx == e.transaction && p.source == e.point).map(|p| p.tx))
    }
}
pub(super) fn original_or_change(
    state: &PalwChainStateV2,
    context: &Gc2DealerContext,
    input: TransactionOutpoint,
    amount: u64,
) -> io::Result<bool> {
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("GC2 fee source has no lock table"))?;
    verify_fee_lock(route, &input, context.terms().payment_budget)?;
    if state.bond(&PalwBondKeyV2(input)).is_some() || context.terms().bonds.iter().any(|bond| bond.0 == input) {
        return Ok(false);
    }
    if context.original_fee_inputs().contains(&input) {
        return Ok(true);
    }
    let Some(raw) = route.aux.get(&(TABLE, change_key(&input)?)) else { return Ok(false) };
    let (budget, value): (Hash64, u64) = borsh::from_slice(raw)?;
    let paid = state.gc2_dealer_stage_payment(input.transaction_id)?;
    Ok(budget == context.terms().payment_budget
        && value == amount
        && paid.is_some_and(|row| {
            row.budget == budget && row.reservation == context.terms().reservation && row.slot == context.grant().round.slot
        }))
}

pub fn verify_stage_transfer(
    params: &Params,
    state: &PalwChainStateV2,
    event: &VerifiedGc2DealerStageV1,
    carrier: &impl VerifiableTransaction,
) -> io::Result<VerifiedGc2StageTransfer> {
    if state.last_point().is_none_or(|p| p.block != event.parent()) || pending(state, event.reservation())?.is_some() {
        return Err(invalid("GC2 stage is outside its source parent or another payment is pending"));
    }
    if state.gc2_consensus_fault_receipt(event.row.profile)?.is_some() {
        return Err(invalid("GC2 new work is halted by the rooted fault receipt"));
    }
    if state.gc2_event_stage_state(event.reservation())?.is_some_and(|c| c.next_stage != Some(event.stage() as u8)) {
        return Err(invalid("GC2 paid proposal is outside its actual predecessor or reserved position"));
    }
    verify_values(params, state, event, carrier)
}
fn verify_values(
    params: &Params,
    state: &PalwChainStateV2,
    event: &VerifiedGc2DealerStageV1,
    carrier: &impl VerifiableTransaction,
) -> io::Result<VerifiedGc2StageTransfer> {
    let point = event.point();
    let parent = state.last_point().ok_or_else(|| invalid("GC2 fee source has no selected state"))?.block;
    let context =
        state.gc2_publication_context(params, parent, event.slot())?.ok_or_else(|| invalid("GC2 stage lacks funded native plan"))?;
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("GC2 stage has no native fee state"))?;
    if context.plan_authorization().is_none_or(|p| !super::super::gc2_dealer_lifecycle::plan2::uses_conditional_funding(p.version))
        || context.terms().reservation != event.reservation()
        || context.profile().id() != event.row.profile
        || carrier.tx().id() != event.transaction_id()
        || !carrier.tx().id_is_current()
        || carrier.tx().subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
    {
        return Err(invalid("GC2 transfer differs from its verified native candidate or original funding"));
    }
    let booking =
        conditional::read(route, event.reservation())?.ok_or_else(|| invalid("GC2 prospective stage lacks signed reservation"))?;
    let stage = booking.stage(event.stage()).ok_or_else(|| invalid("invalid GC2 fee stage"))?;
    let cursor = BudgetCursor::read(state, route, event.reservation())?;
    let i = event.stage();
    if let Some(units) = super::super::gc2_dealer_lifecycle::shared_units::read(route, event.reservation())? {
        let previous = cursor.last.filter(|_| usize::from(cursor.last_stage) == i).map(|_| cursor.last_daa);
        if !units.permits_next(i, cursor.units[i], point.daa_score, previous) {
            return Err(invalid("GC2 stage source is outside its available original marker unit"));
        }
    }
    if !(stage.earliest..=stage.deadline).contains(&point.daa_score)
        || cursor.units[i] >= stage.units
        || cursor.last.is_some()
            && (usize::from(cursor.last_stage) > i
                || !context.event_calendar()
                    && usize::from(cursor.last_stage) < i
                    && cursor.last_daa.checked_add(stage.delay).is_none_or(|after| point.daa_score < after))
    {
        return Err(invalid("GC2 fee stage exceeds signed window, spacing or original units"));
    }
    NativeCarriageMassParamsV22::from_consensus_params(params)
        .check_transaction(&context.policy().stage[i].envelope, carrier)
        .map_err(io::Error::other)?;
    let bytes = carrier
        .inputs()
        .len()
        .checked_mul(std::mem::size_of::<TransactionOutpoint>() + std::mem::size_of::<&UtxoEntry>())
        .and_then(|n| n.checked_add(carrier.tx().outputs.len().checked_mul(std::mem::size_of::<(TransactionOutpoint, u64)>())?))
        .and_then(|n| n.checked_add(1024))
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| invalid("GC2 fee input workspace overflows"))?;
    let owner = crate::palw_native_resource_v1::reserve_native_pending_requests_v1(bytes)
        .map_err(|why| io::Error::new(io::ErrorKind::WouldBlock, why.to_string()))?;
    let mut spent = Vec::with_capacity(carrier.inputs().len());
    let mut entries = Vec::with_capacity(carrier.inputs().len());
    for (index, input) in carrier.inputs().iter().enumerate() {
        let entry = carrier.utxo(index).ok_or_else(|| invalid("unpopulated GC2 fee source"))?;
        if !original_or_change(state, &context, input.previous_outpoint, entry.amount)?
            || entry.is_coinbase
                && entry.block_daa_score.checked_add(params.coinbase_maturity()).is_none_or(|mature| mature > point.daa_score)
        {
            return Err(invalid("GC2 fee source is not mature original sponsor funding or its confirmed change"));
        }
        spent.push(input.previous_outpoint);
        entries.push(entry);
    }
    let (fee, change) = sponsor_balance(carrier, booking.sponsor(), context.policy().fees_per_service_unit)?;
    for (outpoint, _) in &change {
        if route.aux.contains_key(&(TABLE, fee_lock_key(outpoint)?)) || route.aux.contains_key(&(TABLE, change_key(outpoint)?)) {
            return Err(invalid("GC2 stage change collides with an existing source"));
        }
    }
    let opening = StageOpening {
        version: CONDITIONAL_VERSION,
        profile: context.profile().id(),
        event: event.event_id(),
        slot: event.slot(),
        reservation: event.reservation(),
        budget: context.terms().payment_budget,
        tx: carrier.tx().id(),
        tx_hash: hash(carrier.tx()),
        source: point,
        stage: i as u8,
        unit: cursor.units[i],
        fee,
        entries: entry_hash(entries.into_iter())?,
        previous: cursor.last,
    };
    Ok(VerifiedGc2StageTransfer {
        opening,
        coins: std::sync::Arc::new(crate::palw_native_resource_v1::NativeRetainedV1::from_owner_reserved_v1((spent, change), owner)),
    })
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Gc2StageDebit {
    transfer: VerifiedGc2StageTransfer,
    parent: Hash64,
    accepted: PalwBlockContextV2,
}
impl Gc2StageDebit {
    pub fn transfer(&self) -> &VerifiedGc2StageTransfer {
        &self.transfer
    }
    /// Index hint from a sealed ordinary accepted CERT. Readers independently
    /// reauthenticate the exact funding, source transaction and accepting branch.
    pub fn paid_certificate_locator(&self) -> Option<(Hash64, Hash64, Hash64)> {
        let source = &self.transfer.opening;
        (source.stage == 6).then_some((source.profile, source.source.block, self.accepted.block))
    }
}
pub fn verify_pending_stage_transfer(
    params: &Params,
    state: &PalwChainStateV2,
    event: &VerifiedGc2DealerStageV1,
    carrier: &impl VerifiableTransaction,
) -> io::Result<VerifiedGc2StageTransfer> {
    let transfer = verify_values(params, state, event, carrier)?;
    if pending(state, event.reservation())? != Some(transfer.opening) {
        return Err(invalid("GC2 accepted payment changed original source"));
    }
    Ok(transfer)
}
pub fn verify_stage_debit(
    params: &Params,
    state: &PalwChainStateV2,
    accepted: &VerifiedGc2DealerStageAcceptanceV1,
    carrier: &impl VerifiableTransaction,
) -> io::Result<Gc2StageDebit> {
    let event = accepted.publication();
    if state.last_point().is_none_or(|point| point.block != accepted.parent())
        || accepted.point().blue_score <= event.point().blue_score
    {
        return Err(invalid("GC2 debit is outside the selected accepted source"));
    }
    let transfer = verify_pending_stage_transfer(params, state, event, carrier)?;
    if accepted.point().block == crate::blockhash::ORIGIN || accepted.point().block == event.point().block {
        return Err(invalid("GC2 paid receipt requires a real later block"));
    }
    Ok(Gc2StageDebit { transfer, parent: accepted.parent(), accepted: accepted.point() })
}

fn stale() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("GC2 stage transfer no longer matches its accepted source or balance")
}
pub(in crate::palw_state_v2) fn fold_proposal(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    event: &VerifiedGc2DealerStageV1,
    transfer: &VerifiedGc2StageTransfer,
) -> Result<(), PalwStateV2Error> {
    let source = &transfer.opening;
    if *point != source.source
        || event.point() != *point
        || event.event_id() != source.event
        || event.transaction_id() != source.tx
        || event.reservation() != source.reservation
        || pending(&builder.state, source.reservation).map_err(|_| stale())?.is_some()
    {
        return Err(stale());
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(PENDING, source.reservation), Some(source))
}
pub(in crate::palw_state_v2) fn fold_debit(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    debit: &Gc2StageDebit,
) -> Result<(), PalwStateV2Error> {
    let v = &debit.transfer;
    let r = &v.opening;
    if parent.last_point().is_none_or(|p| p.block != debit.parent)
        || *point != debit.accepted
        || pending(&builder.state, r.reservation).map_err(|_| stale())? != Some(*r)
        || builder.state.gc2_dealer_stage_payment(r.tx).map_err(|_| stale())?.is_some()
    {
        return Err(stale());
    }
    let route = builder.state.kernel_route.as_ref().ok_or_else(stale)?;
    let mut cursor = BudgetCursor::read(&builder.state, route, r.reservation).map_err(|_| stale())?;
    if cursor.last != r.previous || cursor.units[usize::from(r.stage)] != r.unit {
        return Err(stale());
    }
    for input in &v.coins.0 {
        verify_fee_lock(route, input, r.budget).map_err(|_| stale())?;
    }
    cursor.units[usize::from(r.stage)] = r.unit.checked_add(1).ok_or_else(stale)?;
    cursor.last = Some(r.tx);
    cursor.last_stage = r.stage;
    cursor.last_daa = r.source.daa_score;
    cursor.paid = cursor.paid.checked_add(r.fee).ok_or_else(stale)?;
    let payment = Gc2StagePayment {
        version: r.version,
        profile: r.profile,
        event: r.event,
        slot: r.slot,
        reservation: r.reservation,
        budget: r.budget,
        tx: r.tx,
        tx_hash: r.tx_hash,
        source: r.source,
        accepted: *point,
        stage: r.stage,
        unit: r.unit,
        fee: r.fee,
        previous: r.previous,
    };
    payment.validate().map_err(|_| stale())?;
    for input in &v.coins.0 {
        builder.write_kernel_row_encoded_v1::<Hash64>(TABLE, &fee_lock_key(input).map_err(|_| stale())?, None)?;
        builder.write_kernel_row_encoded_v1::<(Hash64, u64)>(TABLE, &change_key(input).map_err(|_| stale())?, None)?;
    }
    for (outpoint, amount) in &v.coins.1 {
        builder.write_kernel_row_encoded_v1(TABLE, &fee_lock_key(outpoint).map_err(|_| stale())?, Some(&r.budget))?;
        builder.write_kernel_row_encoded_v1(TABLE, &change_key(outpoint).map_err(|_| stale())?, Some(&(r.budget, *amount)))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(PAID, r.tx), Some(&payment))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(CURSOR, r.reservation), Some(&cursor))?;
    builder.write_kernel_row_encoded_v1::<StageOpening>(TABLE, &key(PENDING, r.reservation), None)?;
    super::super::gc2_dealer_lifecycle::selected_slots::observe_payment(builder, r.reservation, usize::from(r.stage), point)
}
crate::palw_native_resource_v1::native_struct!(StageOpening;version,profile,event,slot,reservation,budget,tx,tx_hash,source,stage,unit,fee,entries,previous);
crate::palw_native_resource_v1::wire::wire_struct!(StageOpening;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,PalwBlockContextV2,u8,u16,u64,Hash64,Option<Hash64>);
crate::palw_native_resource_v1::native_struct!(VerifiedGc2StageTransfer;opening,coins);
crate::palw_native_resource_v1::native_struct!(Gc2StageDebit;transfer,parent,accepted);

#[cfg(test)]
mod tests {
    use super::super::record::{PublicationRecord, VerifiedGc2DealerStageV1};
    use super::*;
    use crate::{
        config::params::palw_t12_shipped_params,
        palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
        palw_mode_v2::PalwConsensusMode,
        palw_native_resource_v1::NativeRetainedV1,
        palw_state_v2::{PalwStateDeltaV2, PalwTransitionExtrasV1, apply_delta_v2, revert_delta_v2},
        tx::{TransactionInput, TransactionOutput},
    };
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn p(n: u64) -> PalwBlockContextV2 {
        PalwBlockContextV2 { block: h(n), daa_score: 99, blue_score: n, subsidy: 0 }
    }
    #[test]
    fn gc2_actual_acceptance_moves_exact_budget_and_change_once_and_undo_restores_proposal() {
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("v2") };
        let extras = PalwTransitionExtrasV1::default();
        let script = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&[4; 64]);
        let spent = TransactionOutpoint::new(h(50), 5);
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(spent, vec![], 0, 1)],
            vec![TransactionOutput::new(12, script.clone()), TransactionOutput::new(15, script.clone())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
            0,
            vec![1],
        );
        let entry = UtxoEntry::new(30, script, 45, false);
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(90), h(91)), None, Default::default());
        let profile = crate::palw_gc2::profile::fixture_profile_p2(h(42));
        let claim = crate::palw_state_v2::gc2_original_receipt::tests::install_funded_fault_source(
            &mut route,
            profile.manifest(),
            h(131),
            3,
            h(132),
            h(133),
            h(134),
            30,
        );
        let slot = h(6); // Registered slot fixed by the native Original fixture.
        let event = VerifiedGc2DealerStageV1 {
            row: PublicationRecord {
                version: 1,
                profile: profile.id(),
                slot,
                reservation: h(4),
                event: h(5),
                point: p(20),
                parent: p(19).block,
                transaction: tx.id(),
                marker: h(7),
                stage: 6,
                kind: super::super::record::CERTIFICATE,
                round: h(8),
                preparation: h(41),
                claim,
                close: h(42),
                consent: h(43),
                batch: h(44),
                selection: h(45),
                qualification: h(46),
                first_share_position: 10,
                seed: [9; 32],
            },
        };
        let opening = StageOpening {
            version: 3,
            profile: profile.id(),
            event: h(5),
            slot,
            reservation: h(4),
            budget: h(9),
            tx: tx.id(),
            tx_hash: hash(&tx),
            source: p(20),
            stage: 6,
            unit: 0,
            fee: 3,
            entries: entry_hash([&entry].into_iter()).unwrap(),
            previous: None,
        };
        let changes = vec![(TransactionOutpoint::new(tx.id(), 0), 12), (TransactionOutpoint::new(tx.id(), 1), 15)];
        let proof = VerifiedGc2StageTransfer {
            opening,
            coins: std::sync::Arc::new(NativeRetainedV1::from_owner_reserved_v1((vec![spent], changes.clone()), None)),
        };
        assert!(proof.matches(&tx, std::slice::from_ref(&entry)));
        let mut different = entry.clone();
        different.amount = 31;
        assert!(!proof.matches(&tx, &[different]));
        route.aux.insert((TABLE, fee_lock_key(&spent).unwrap()), borsh::to_vec(&h(9)).unwrap());
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(route);
        parent.last_point = Some(p(19));
        let mut proposal = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        fold_proposal(&mut proposal, &p(20), &event, &proof).unwrap();
        super::super::record::fold(&mut proposal, &parent, &p(20), &event).unwrap();
        assert!(proposal.state.gc2_dealer_stage_payment(tx.id()).unwrap().is_none());
        assert!(verify_fee_lock(proposal.state.kernel_route.as_ref().unwrap(), &spent, h(9)).is_ok());
        let proposed = PalwStateDeltaV2 { point: p(20), entries: proposal.entries };
        let mut source = apply_delta_v2(&parent, &proposed, &bundle.state).unwrap();
        source.last_point = Some(p(20));
        assert_eq!(source.gc2_certified_panel_slots_after_v2(p(20).block, None, 1).unwrap(), (vec![], None));
        let mut accept = TransitionBuilder::new(&source, &bundle.state, false, false, false, false, &extras);
        let debit = Gc2StageDebit { transfer: proof, parent: p(20).block, accepted: p(21) };
        assert!(fold_debit(&mut accept, &source, &p(22), &debit).is_err());
        fold_debit(&mut accept, &source, &p(21), &debit).unwrap();
        assert!(fold_debit(&mut accept, &source, &p(21), &debit).is_err());
        let delta = PalwStateDeltaV2 { point: p(21), entries: accept.entries };
        let paid = apply_delta_v2(&source, &delta, &bundle.state).unwrap();
        let tip = paid.last_point().unwrap().block;
        assert_eq!(paid.gc2_certified_panel_slots_after_v2(tip, None, 1).unwrap(), (vec![slot], None));
        assert!(paid.gc2_certified_panel_slots_after_v2(tip, Some(slot), 1).unwrap().0.is_empty());
        assert!(paid.gc2_certified_panel_slots_after_v2(h(999), None, 1).is_err());
        let receipt = paid.gc2_dealer_stage_payment(tx.id()).unwrap().unwrap();
        assert_eq!((receipt.actual_fee(), receipt.accepted_at()), (3, p(21)));
        let route = paid.kernel_route.as_ref().unwrap();
        assert!(verify_fee_lock(route, &spent, h(9)).is_err());
        for (out, value) in &changes {
            verify_fee_lock(route, out, h(9)).unwrap();
            assert_eq!(
                borsh::from_slice::<(Hash64, u64)>(route.aux.get(&(TABLE, change_key(out).unwrap())).unwrap()).unwrap(),
                (h(9), *value)
            );
        }
        super::super::economic_snapshot::validate_snapshot(route).unwrap();
        let mut closeout = TransitionBuilder::new(&paid, &bundle.state, false, false, false, false, &extras);
        assert!(super::super::fee_release::release_change(&mut closeout, &receipt).unwrap());
        assert!(super::super::fee_release::release_change(&mut closeout, &receipt).unwrap());
        assert!(!super::super::fee_release::release_change(&mut closeout, &receipt).unwrap());
        let unlock = PalwStateDeltaV2 { point: p(23), entries: closeout.entries };
        let unlocked = apply_delta_v2(&paid, &unlock, &bundle.state).unwrap();
        assert_eq!(unlocked.gc2_dealer_stage_payment(tx.id()).unwrap(), Some(receipt));
        for (out, _) in &changes {
            assert!(verify_fee_lock(unlocked.kernel_route.as_ref().unwrap(), out, h(9)).is_err());
            assert!(!unlocked.kernel_route.as_ref().unwrap().aux.contains_key(&(TABLE, change_key(out).unwrap())));
        }
        assert_eq!(revert_delta_v2(&unlocked, &unlock, &bundle.state).unwrap().kernel_route, paid.kernel_route);
        let undo = revert_delta_v2(&paid, &delta, &bundle.state).unwrap();
        assert_eq!(undo.kernel_route, source.kernel_route);
        assert!(undo.gc2_dealer_stage_payment(tx.id()).unwrap().is_none());
        assert_eq!(undo.gc2_pending_stage_transaction(p(20).block).unwrap(), Some(tx.id()));
    }
}
