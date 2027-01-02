//! Off-chain admission. Only the selected ledger establishes acceptance.
//! A bundle is a durable exclusion, never a source of spending permission.
use super::{
    JobFunding,
    autonomy_policy::{Reservation, SourceClass, digest},
    invalid,
    job_preflight::check_publication,
};
use crate::palw_tb1_holder::fee_scope::reservation_home;
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64, api::ConsensusApi, config::params::Params, palw_fast_final600::offer::JobOfferV1, tx::TransactionOutpoint,
};
use misaka_input_reservations::jobs::{Ledger, Row};
use misaka_palw_remote::tb1_exposure::resident_authority::ResidentJobTrialV1 as Trial;
use std::{collections::BTreeMap, io, path::Path};

mod retained;
pub(in crate::palw_tb1_holder::successor_exchange) mod outbox;

fn uncertain() -> io::Error {
    invalid("SigningStateUncertain: Job resource owner, budget or retained trial changed")
}

#[derive(Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Snapshot {
    parent: Hash64,
    root: Hash64,
    epoch: u64,
    generation: u64,
    blue: u64,
    daa: u64,
    schedule: Hash64,
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
struct Bundle {
    format: [u8; 8],
    genesis: Hash64,
    worker: Hash64,
    custody: Hash64,
    trial: Trial,
    // None denotes an existing trial imported without attributing it a
    // fabricated historical candidate clock or refunding its authority.
    initial: Option<Snapshot>,
    carrier: Option<(Hash64, Reservation, [u64; 3])>,
    income: Option<Hash64>,
}

impl Bundle {
    fn decode(row: &Row, genesis: Hash64) -> io::Result<Self> {
        if !row.committed {
            return Err(uncertain());
        }
        let value: Self = borsh::from_slice(&row.bytes)?;
        if value.format != *b"JOBHOLD1"
            || value.genesis != genesis
            || value.trial.offer.id() != row.owner
            || value.worker == Hash64::default()
            || borsh::to_vec(&value)? != row.bytes
        {
            return Err(uncertain());
        }
        value.inputs()?;
        Ok(value)
    }

    fn inputs(&self) -> io::Result<Vec<(TransactionOutpoint, Hash64)>> {
        let offer = &self.trial.offer;
        // Bonds are charged by amount in the native projection. Only the
        // actual spendable inputs need exclusive outpoint locks.
        let mut inputs = vec![(offer.original_fee.input, Hash64::default())];
        if let Some(review) = offer.review {
            inputs.push((review.fee_input, Hash64::default()));
        }
        if self.income.is_some_and(|id| id == Hash64::default())
            || self.income.is_some() != self.carrier.as_ref().is_some_and(|(_, cost, _)| {
                cost.source_class == SourceClass::EarnedServiceIncome
            })
        {
            return Err(uncertain());
        }
        if let Some((policy, cost, _)) = &self.carrier {
            let [point] = cost.sources.as_slice() else { return Err(uncertain()) };
            if *policy == Hash64::default()
                || cost.action == Hash64::default()
                || cost.binding != digest(&[])
                || !matches!(cost.source_class, SourceClass::SpendableNative | SourceClass::EarnedServiceIncome)
                || cost.input_sompi <= cost.fee_sompi
                || cost.fee_sompi == 0
                || cost.signed_bytes == 0
            {
                return Err(uncertain());
            }
            inputs.push((*point, cost.action));
        }
        for (i, (p, _)) in inputs.iter().enumerate() {
            if *p == offer.job.quote.funding_bond.0
                || offer.review.is_some_and(|r| r.miner_bond.0 == *p)
                || inputs[..i].iter().any(|(previous, _)| previous == p)
            {
                return Err(uncertain());
            }
        }
        Ok(inputs)
    }
}

fn ledger(root: &Path, genesis: Hash64) -> io::Result<Ledger> {
    Ledger::open(&reservation_home(root)?, genesis)
}

pub(in crate::palw_tb1_holder::successor_exchange) fn receipt(trial: &Trial) -> String {
    format!("resident-job-resources-v1-{}-{}", trial.template, trial.ordinal)
}

fn custody(root: &Path) -> io::Result<Hash64> {
    use std::os::unix::fs::MetadataExt;
    let directory = root.canonicalize()?;
    let m = directory.metadata()?;
    Ok(digest(&borsh::to_vec(&(b"job-custody-v1", directory.as_os_str().as_encoded_bytes(), m.dev(), m.ino()))?))
}

fn attest(root: &Path, bundle: &Bundle) -> io::Result<()> {
    if custody(root)? != bundle.custody {
        return Err(uncertain());
    }
    let sum = digest(&borsh::to_vec(bundle)?);
    super::super::retain_once(root, &receipt(&bundle.trial), sum.as_byte_slice())
}

/// Local facts kept only until signing. No addition to the durable bundle.
pub(in crate::palw_tb1_holder::successor_exchange) struct Inventory {
    pub checked: kaspa_consensus_core::palw_state_v2::fast_jobs::JobResourcesV1,
    pub confirmation: Option<(u32, Hash64)>,
    pub retained: io::Result<retained::Holds>,
    pub prepared: io::Result<kaspa_consensus_core::palw_state_v2::fast_jobs::PreparedJobRoomV1>,
}

fn live(
    native: &dyn ConsensusApi,
    params: &Params,
    tip: Hash64,
    epoch: u64,
    offer: &JobOfferV1,
    pending: &[JobOfferV1],
    inspect_later: bool,
) -> io::Result<(Snapshot, Inventory)> {
    let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
    let view = (tip, epoch, generation);
    check_publication(native, view)?;
    let (blue, daa) = native.palw_tb1_candidate_clock(tip)?;
    let mut inventory = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        let point = state.last_point().ok_or(io::ErrorKind::WouldBlock)?;
        if inventory.is_some()
            || point.block != tip
            || point.blue_score >= blue
            || point.daa_score > daa
            || state.fast_cycle_offer(offer.id())?.is_some()
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // Only the initial unsigned read needs a forecast. Replays, signing
        // and commit must never depend on a future service estimate.
        let mut prepared = Err(io::ErrorKind::WouldBlock.into());
        let checked = if inspect_later && offer.review.is_some() {
            state.check_fast_job_resources_with_room_v1(params, native, blue, daa, offer, pending, Some(&mut prepared))?
        } else {
            state.check_fast_job_resources_v1(params, native, blue, daa, offer, pending)?
        };
        let confirmation = if offer.review.is_some() {
            state.gc2_protocol_manifest()?.map(|m| (m.confirmation_depth, Hash64::from_bytes(m.confirmation_work_le)))
        } else { None };
        // Reporting old obligations cannot suspend independent intake. The
        // actual proposal was checked above against the native lock index.
        let retained = if inspect_later && offer.review.is_some() {
            retained::read(state, native, offer, pending)
        } else {
            Err(io::ErrorKind::WouldBlock.into())
        };
        inventory = Some(Inventory { checked, confirmation, prepared, retained });
        Ok(())
    })?;
    if (blue, daa) != native.palw_tb1_candidate_clock(tip)? {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    check_publication(native, view)?;
    let inventory = inventory.ok_or(io::ErrorKind::WouldBlock)?;
    Ok((Snapshot {
        parent: tip,
        root: inventory.checked.state_root,
        epoch,
        generation,
        blue,
        daa,
        schedule: digest(&borsh::to_vec(&(params.consensus_params_id(), params.consensus_schedule_id()))?),
    }, inventory))
}

// Exclusion spans the final view check, not the signing operation or the
// network. Dropping a prepared attempt cannot remove an older commitment.
pub(in crate::palw_tb1_holder::successor_exchange) struct Attempt {
    pub(in crate::palw_tb1_holder::successor_exchange) inventory: Inventory,
    pub(in crate::palw_tb1_holder::successor_exchange) payments: io::Result<Option<super::minimal_payment::PaymentRoom>>,
    ledger: Ledger,
    bundle: Bundle,
    pending: Vec<JobOfferV1>,
    inputs: Vec<(TransactionOutpoint,Hash64)>,
    snapshot: Snapshot,

    _payer_writer: Option<std::fs::File>,
}

fn same_owner(old: &Bundle, worker: Hash64, trial: &Trial, local: bool) -> io::Result<()> {
    if old.worker != worker || old.trial != *trial || !local {
        return Err(uncertain());
    }
    Ok(())
}

fn inspect(book: &Ledger, genesis: Hash64, worker: Hash64, trial: &Trial) -> io::Result<(Option<Bundle>, Vec<JobOfferV1>)> {
    let mut own = None;
    let mut pending = Vec::new();
    for row in book.rows() {
        let item = Bundle::decode(row, genesis)?;
        if row.owner == trial.offer.id() || (item.trial.template, item.trial.ordinal) == (trial.template, trial.ordinal) {
            same_owner(&item, worker, trial, row.local)?;
            if own.replace(item).is_some() {
                return Err(uncertain());
            }
        } else {
            pending.push(item.trial.offer);
        }
    }
    Ok((own, pending))
}

fn selected_inputs(root:&Path, params:&Params, native:&dyn ConsensusApi, snapshot:&Snapshot, bundle:&Bundle)
    -> io::Result<Vec<(TransactionOutpoint,Hash64)>> {
    let mut inputs = bundle.inputs()?;
    if params.is_paid_split_genesis() && bundle.trial.offer.review.is_some() {
        let pair = misaka_palw_remote::tb1_exposure::minimal_producer::template::response_stock(
            root,params,native,snapshot.parent,snapshot.daa,&bundle.trial)?;
        inputs.extend(pair.map(|point|(point,Hash64::default())));
        check_publication(native,(snapshot.parent,snapshot.epoch,snapshot.generation))?;
    }
    Ok(inputs)
}

pub(in crate::palw_tb1_holder::successor_exchange) fn acquire(
    root: &Path,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    worker: Hash64,
    trial: &Trial,
    payer: Option<&JobFunding<'_>>,
    daa: u64,
) -> io::Result<Attempt> {
    let genesis = params.genesis.hash;
    let payments = match payer.and_then(|p| p.fees.minimal_payments.as_ref()) {
        Some(policy) if trial.offer.review.is_some() => policy.quote_room(params, native, tip, epoch, daa, &trial.offer),
        _ => Ok(None),
    };
    let enforce = params.is_paid_split_genesis() && trial.offer.review.is_some();
    if enforce && payer.and_then(|p| p.fees.minimal_payments.as_ref()).is_none_or(|policy|
        trial.offer.review.is_none_or(|terms| terms.fee_transaction_maximum_sompi > policy.cap())) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let payer_writer = payer.map(|p| p.job_writer(root)).transpose()?.flatten();
    let mut ledger = ledger(root, genesis)?;
    let (old, pending) = inspect(&ledger, genesis, worker, trial)?;
    // Recovered commitments go through the original authority journal.
    // An apparently fresh caller must never take that signing turn.
    if old.is_some() {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let (snapshot, inventory) = live(native, params, tip, epoch, &trial.offer, &pending, payer.is_some())?;
    if snapshot.daa != daa {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if enforce {
        let room = payments.as_ref().ok().and_then(Option::as_ref).ok_or(io::ErrorKind::WouldBlock)?;
        let prior = inventory.retained.as_ref().map_err(|_| io::ErrorKind::WouldBlock)?;
        prior.require_room(native, params, &trial.offer, room)?;
    }
    // The unsigned lane may yield to another funded Job on a local
    // capacity hold. Do not first write a signing intent or charge a fee.
    if let Err(e) = misaka_palw_remote::delivery::DeliveryRun::preview_resident_job(root, params, trial) {
        kaspa_core::debug!("[palw-tb1-holder] Job {} delivery reservation unavailable: {e}", trial.offer.id());
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if payer.is_some() && trial.offer.review.is_some() {
        // Do not consume the finite signing action for a packet which is
        // already known not to fit. The actual signer obtains its own hold.
        outbox::preview(root, trial)?;
    }
    let carrier = payer.map(|p| p.job_cost(worker, ledger.shared())).transpose()?.flatten();
    if root.join(receipt(trial)).try_exists()? {
        return Err(uncertain());
    }
    let income = payer.map(|p| p.job_income()).transpose()?.flatten();
    let bundle = Bundle {
        format: *b"JOBHOLD1",
        genesis,
        worker,
        custody: custody(root)?,
        trial: trial.clone(),
        initial: Some(snapshot.clone()),
        carrier,
        income,
    };
    let inputs = selected_inputs(root,params,native,&snapshot,&bundle)?;
    ledger.reserve(trial.offer.id(), &borsh::to_vec(&bundle)?, &inputs)?;
    Ok(Attempt { inventory, payments, ledger, bundle, pending, inputs, snapshot, _payer_writer: payer_writer })
}

impl Snapshot {
    fn require_same_view(&self, current: &Self) -> io::Result<()> {
        if self != current {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

impl Attempt {
    pub(in crate::palw_tb1_holder::successor_exchange) fn current_generation(&self) -> u64 {
        self.snapshot.generation
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn forecast_current(&self, native: &dyn ConsensusApi) -> io::Result<()> {
        let s = &self.snapshot;
        self.ledger.check()?;
        if native.palw_tb1_candidate_clock(s.parent)? != (s.blue, s.daa) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        check_publication(native, (s.parent, s.epoch, s.generation))
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn claimed_inputs(&self, points: &[TransactionOutpoint]) -> io::Result<Vec<bool>> {
        self.ledger.claimed_inputs(points)
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn committed_offers(&self) -> &[JobOfferV1] {
        &self.pending
    }

    pub(in crate::palw_tb1_holder::successor_exchange) fn commit(
        mut self,
        root: &Path,
        params: &Params,
        native: &dyn ConsensusApi,
        payer: Option<&mut JobFunding<'_>>,
    ) -> io::Result<()> {
        let s = &self.snapshot;
        let offer = &self.bundle.trial.offer;
        // Freeze only a real priced trial. The final native view check
        // below still precedes commitment of the signing reservation.
        misaka_palw_remote::delivery::DeliveryRun::bind_resident_job(root, params, &self.bundle.trial)?;
        if let Some(p) = payer.as_deref() {
            p.stage_job_source(root, native, offer, self.bundle.income)?;
        }
        s.require_same_view(&live(native, params, s.parent, s.epoch, offer, &self.pending, false)?.0)?;
        if selected_inputs(root,params,native,s,&self.bundle)? != self.inputs || custody(root)? != self.bundle.custody {
            return Err(uncertain());
        }
        self.ledger.commit(offer.id())?;
        self.ledger.check()?;
        if let Some((policy, cost, _)) = &self.bundle.carrier {
            payer.ok_or_else(uncertain)?.remember_job_cost(root, *policy, cost, self.bundle.income)?;
        }
        attest(root, &self.bundle)
    }
}

pub(super) fn same_cost(a: &Reservation, b: &Reservation) -> bool {
    a.action == b.action
        && a.sources == b.sources
        && a.source_class == b.source_class
        && a.fee_sompi == b.fee_sompi
        && a.input_sompi == b.input_sompi
        && a.signed_bytes == b.signed_bytes
}

pub(in crate::palw_tb1_holder::successor_exchange) fn recheck(
    root: &Path,
    params: &Params,
    native: &dyn ConsensusApi,
    tip: Hash64,
    epoch: u64,
    worker: Hash64,
    trial: &Trial,
) -> io::Result<()> {
    misaka_palw_remote::delivery::DeliveryRun::recheck_resident_job(root, params.genesis.hash, trial)?;
    let book = ledger(root, params.genesis.hash)?;
    let (item, pending) = inspect(&book, params.genesis.hash, worker, trial)?;
    let item = item.ok_or_else(uncertain)?;
    attest(root, &item)?;
    let (snapshot, _) = live(native, params, tip, epoch, &trial.offer, &pending, false)?;
    if params.is_paid_split_genesis() && trial.offer.review.is_some() {
        let inputs = selected_inputs(root,params,native,&snapshot,&item)?;
        book.check_committed(trial.offer.id(),&borsh::to_vec(&item)?,&inputs)?;
    }
    book.check()
}

pub(super) fn bind(root: &Path, genesis: Hash64, offer: Hash64, point: TransactionOutpoint, action: Hash64) -> io::Result<()> {
    let mut book = ledger(root, genesis)?;
    // Selected Jobs may originate outside this holder set.
    if let Some(row) = book.rows().iter().find(|r| r.owner == offer) {
        let item = Bundle::decode(row, genesis)?;
        let proof = &item.trial.offer;
        // Later review debits use the selected account's change head.
        // Never transfer the original hold to a different UTXO.
        let initial = proof.original_fee.input == point || proof.review.is_some_and(|r| r.fee_input == point);
        if initial {
            book.bind(offer, point, action)?;
        }
    }
    Ok(())
}

pub(super) fn costs(root: &Path, genesis: Hash64, policy: Hash64) -> io::Result<BTreeMap<Hash64, (Reservation, Option<Hash64>)>> {
    let book = ledger(root, genesis)?;
    let mut out = BTreeMap::new();
    for row in book.rows() {
        let bundle = Bundle::decode(row, genesis)?;
        if let Some((id, cost, _)) = bundle.carrier
            && id == policy
        {
            if !row.local || bundle.custody != custody(root)? || out.insert(cost.action, (cost, bundle.income)).is_some() {
                return Err(uncertain());
            }
        }
    }
    book.check()?;
    Ok(out)
}

// The freeze precedes both the worker action and its no-clobber intent.
// Replaying the accounting debit does not call a signer. Never use a
// missing intent as evidence that the action was not attempted.
pub(in crate::palw_tb1_holder::successor_exchange) fn prepared(
    root: &Path,
    genesis: Hash64,
    worker: Hash64,
    template: Hash64,
) -> io::Result<Vec<(Trial, u64)>> {
    let book = ledger(root, genesis)?;
    let mut out = Vec::new();
    for row in book.rows() {
        let item = Bundle::decode(row, genesis)?;
        if item.trial.template != template {
            continue;
        }
        if item.worker != worker || !row.local || item.custody != custody(root)? {
            return Err(uncertain());
        }
        if let Some(clock) = item.initial {
            out.push((item.trial, clock.daa));
        }
    }
    book.check()?;
    Ok(out)
}

pub(in crate::palw_tb1_holder::successor_exchange) fn restore(
    root: &Path,
    genesis: Hash64,
    worker: Hash64,
    trials: &BTreeMap<u64, Trial>,
) -> io::Result<()> {
    if trials.is_empty() {
        return Ok(());
    }
    let mut book = ledger(root, genesis)?;
    let mut rows = BTreeMap::new();
    for row in book.rows() {
        let item = Bundle::decode(row, genesis)?;
        let key = (item.trial.template, item.trial.ordinal);
        if rows.insert(key, (item, row.local)).is_some() {
            return Err(uncertain());
        }
    }
    for trial in trials.values() {
        if let Some((item, local)) = rows.get(&(trial.template, trial.ordinal)) {
            same_owner(item, worker, trial, *local)?;
            attest(root, item)?;
        } else {
            if root.join(receipt(trial)).try_exists()? {
                return Err(uncertain());
            }
            // Earlier software may already have transferred these inputs to
            // Original/review rows. Keep the existing payer rows authoritative
            // and include the frozen offer in every subsequent projection.
            let item = Bundle {
                format: *b"JOBHOLD1",
                genesis,
                worker,
                custody: custody(root)?,
                trial: trial.clone(),
                initial: None,
                carrier: None,
                income: None,
            };
            book.reserve_legacy(trial.offer.id(), &borsh::to_vec(&item)?, &item.inputs()?)?;
            book.commit(trial.offer.id())?;
            attest(root, &item)?;
        }
    }
    Ok(())
}

pub(super) fn check_carrier(
    root: &Path,
    params: &Params,
    offer: Hash64,
    policy: Hash64,
    record: &Reservation,
    mass: [u64; 3],
) -> io::Result<()> {
    let book = ledger(root, params.genesis.hash)?;
    let row = book.rows().iter().find(|r| r.owner == offer && r.local).ok_or_else(uncertain)?;
    let item = Bundle::decode(row, params.genesis.hash)?;
    attest(root, &item)?;
    if mass.iter().any(|n| *n > params.max_block_mass) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if let Some((id, held, quoted)) = item.carrier {
        if policy != id || !same_cost(&held, record) || mass != quoted {
            return Err(uncertain());
        }
    }
    book.check()
}

#[cfg(test)]
mod tests;
