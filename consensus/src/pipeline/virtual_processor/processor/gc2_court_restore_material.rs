//! A material fee is carried in the block whose PALW journal records
//! the duty. Its transaction is spent when that block becomes the
//! security parent of the next selected block. Keep these clocks apart.
use super::super::super::payout_restore::PayoutAdditions;
use super::super::super::bmr1_restore::material::{Leg, TipInputs};
use super::{Hash64, HeaderStoreReader, MaterialCharge, Transaction, VirtualStateProcessor, invalid, io, reader_store_io_error};
use kaspa_consensus_core::{
    acceptance_data::AcceptanceData,
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_tb1::panel_material::MaterialPayment,
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_database::prelude::StoreError;
use std::collections::BTreeMap;

#[path = "gc2_court_restore_related.rs"]
mod related;

pub(super) fn signed_leg(txs: &[Transaction], tx: &Transaction, payment: MaterialPayment) -> io::Result<Leg> {
    payment.check_gc2_signed_debit(tx)?;
    let index = txs.iter().position(|t| std::ptr::eq(t, tx)).ok_or_else(|| invalid("direct material payment outside its carrier"))?;
    Leg::read(index, tx, payment)
}

pub(super) fn leg(txs: &[Transaction], tx: &Transaction, id: Hash64, charge: &MaterialCharge) -> io::Result<Leg> {
    let index = txs.iter().position(|item| std::ptr::eq(item, tx)).ok_or_else(|| invalid("material receipt points outside body"))?;
    Leg::read(index, tx, MaterialPayment { transaction: id, input: charge.input, payer: charge.payer, fee: charge.amount })
}

// A normal change output can net out in its own acceptance. If a later
// Court debit spends it, that coin must have survived the producing edge.
#[derive(Clone, Copy)]
enum Change {
    Unclaimed,
    Required(u64),
    Seen,
}

#[derive(Clone, Copy)]
enum Prior {
    Retained(Hash64),
    // For a carrier immediately before the checkpoint the two
    // bounds coincide. Neither bound by itself proves a debit.
    Archived { from: u64, through: u64 },
}

// Both a selected debit and an unspent tip input must agree with
// the same prior change. An unrelated initial input may be a reward.
fn prior_matches(prior: Option<Prior>, created: u64, reward: bool) -> bool {
    match prior {
        None => true,
        Some(Prior::Retained(_)) => !reward,
        Some(Prior::Archived { from, through }) => !reward && (from..=through).contains(&created),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Purpose {
    Ordinary,
    Delivery(Hash64),
    ResolvedNotice(Hash64),
    // This is still the physical delivery turn. The earlier notice
    // contributes only a negative custody check at the pinned boundary.
    ClearedArchive { claim: Hash64, source: Hash64 },
}

struct Turn {
    purpose: Purpose,
    daa: u64,
    main: Leg,
    reference: Option<Leg>,
    prior: [Option<Prior>; 2],
    spent: [Option<u64>; 2],
    change: [Change; 2],
    // Observations require a surviving output but do not consume it.
    // Its creating edge cannot be later than the first funded turn.
    observed_by: [Option<u64>; 2],
}

impl Turn {
    fn new(daa: u64, main: Leg, reference: Option<Leg>) -> io::Result<Self> {
        if reference.is_some_and(|r| r.id == main.id || r.input == main.input || r.ordinal == main.ordinal) {
            return Err(invalid("material transaction and reference overlap"));
        }
        Ok(Self {
            purpose: Purpose::Ordinary,
            daa,
            main,
            reference,
            prior: [None; 2],
            spent: [None; 2],
            change: [Change::Unclaimed; 2],
            observed_by: [None; 2],
        })
    }
    fn accepted(&self, parent: Hash64, groups: &AcceptanceData) -> io::Result<()> {
        // GC2 places the security parent first. An equal id in a
        // competing contributor or a later edge cannot discharge it.
        let group = groups
            .first()
            .filter(|g| g.block_hash == parent)
            .ok_or_else(|| invalid("material carrier is not first in its accepting edge"))?;
        for leg in std::iter::once(self.main).chain(self.reference) {
            let mut matches =
                group.accepted_transactions.iter().filter(|t| t.index_within_block == leg.ordinal || t.transaction_id == leg.id);
            if matches.next().map(|t| (t.transaction_id, t.index_within_block)) != Some((leg.id, leg.ordinal))
                || matches.next().is_some()
                || groups[1..].iter().any(|g| g.accepted_transactions.iter().any(|t| t.transaction_id == leg.id))
            {
                return Err(invalid("material payment has no unique accepted position"));
            }
        }
        Ok(())
    }

    fn leg(&self, id: Hash64) -> Option<(usize, Leg)> {
        if self.main.id == id { Some((0, self.main)) } else { self.reference.filter(|r| r.id == id).map(|r| (1, r)) }
    }

    fn observe(&mut self, accepted: u64, removed: bool, point: TransactionOutpoint, coin: UtxoEntry) -> Result<(), StoreError> {
        let (index, leg) = if self.main.input == point {
            (0, self.main)
        } else if let Some(other) = self.reference.filter(|r| r.input == point) {
            (1, other)
        } else {
            if let Some((index, leg)) = self.leg(point.transaction_id) {
                let stale = match self.change[index] {
                    Change::Unclaimed => false,
                    Change::Required(creation) => creation != accepted,
                    Change::Seen => true,
                };
                if removed
                    || point.index != 0
                    || stale
                    || self.observed_by[index].is_some_and(|at| accepted > at)
                    || !leg.created(&coin, accepted)
                {
                    return Err(StoreError::DataInconsistency("material change differs from its accepted output".into()));
                }
                self.change[index] = Change::Seen;
            }
            return Ok(());
        };
        if !removed
            || self.spent[index].is_some()
            || !prior_matches(self.prior[index], coin.block_daa_score, coin.is_coinbase)
            || leg.check(&coin, self.daa).is_err()
        {
            return Err(StoreError::DataInconsistency("material charge contradicts physical UTXO debit".into()));
        }
        self.spent[index] = Some(coin.block_daa_score);
        Ok(())
    }

    fn finish(self) -> io::Result<Self> {
        if self.spent.map(|v| v.is_some()) != [true, self.reference.is_some()] {
            return Err(invalid("material fee or its separately charged reference was not spent"));
        }
        if self
            .change
            .iter()
            .zip(self.observed_by)
            .any(|(c, at)| matches!(c, Change::Required(_)) || at.is_some() && !matches!(c, Change::Seen))
        {
            return Err(invalid("reused material change is missing from its accepting edge"));
        }
        Ok(self)
    }
}

type Slot = (Turn, Option<NativeDemandLeaseV1>);
type FundedTurn<'a> = dyn FnMut(Hash64, u64, Hash64, [TransactionOutpoint; 2], [u64; 2]) -> io::Result<()> + 'a;
// Signed pre-floor change is a consistency witness only. Never put it
// into the map of turns that can contribute an authenticated debit.
struct ArchivedLeg {
    leg: Leg,
    block: Hash64,
    daa: u64,
    blue: u64,
    linked: std::cell::Cell<bool>,
    lease: Option<NativeDemandLeaseV1>,
}

impl ArchivedLeg {
    fn link(&self, debit: Leg) -> io::Result<()> {
        if !self.leg.funds(debit) || self.linked.replace(true) {
            return Err(invalid("archived material change reused twice or with a different amount or owner"));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Archive(BTreeMap<Hash64, ArchivedLeg>);

impl Archive {
    pub(super) fn remember(&mut self, leg: Leg, block: Hash64, daa: u64, blue: u64) -> io::Result<()> {
        let held = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, ArchivedLeg>() as u64)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        let std::collections::btree_map::Entry::Vacant(slot) = self.0.entry(leg.id) else {
            return Err(invalid("duplicate archived material change source"));
        };
        let saved = slot.insert(ArchivedLeg { leg, block, daa, blue, linked: std::cell::Cell::new(false), lease: held });
        if let Some(lease) = &saved.lease {
            lease.materialized_v1();
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Trail {
    turns: BTreeMap<Hash64, Slot>,
    pub(super) archived: Archive,
    related: Option<related::Sources>,
}

// One authenticated diff must account for both sides of this step.
struct PaidEdge {
    turn: Option<Turn>,
    payouts: Option<PayoutAdditions>,
}

impl PaidEdge {
    fn observe(&mut self, daa: u64, removed: bool, point: TransactionOutpoint, coin: UtxoEntry) -> Result<(), StoreError> {
        if let Some(batch) = &mut self.payouts {
            batch.observe(daa, removed, point, &coin)?;
        }
        if let Some(turn) = &mut self.turn {
            turn.observe(daa, removed, point, coin)?;
        }
        Ok(())
    }

    fn finish(self) -> io::Result<Option<Turn>> {
        if let Some(batch) = self.payouts {
            batch.finish()?;
        }
        self.turn.map(Turn::finish).transpose()
    }
}

impl Trail {
    pub(super) fn has_turn(&self, block: Hash64) -> bool {
        self.turns.contains_key(&block)
    }

    pub(super) fn scope(&mut self, claim: Hash64) {
        self.related = Some(related::Sources::new(claim));
    }

    pub(super) fn remember(&mut self, block: Hash64, daa: u64, main: Leg, reference: Option<Leg>) -> io::Result<()> {
        self.remember_as(block, daa, main, reference, Purpose::Ordinary)
    }

    // Only signed deliveries are candidates for a notice removal. The
    // inserted notice itself never becomes another search candidate.
    pub(super) fn next_delivery(&self, previous: Option<Hash64>) -> Option<(Hash64, u64, Hash64)> {
        use std::ops::Bound::{Excluded, Unbounded};
        self.turns.range((previous.map_or(Unbounded, Excluded), Unbounded)).find_map(|(&block, (turn, _))| {
            let Purpose::Delivery(claim) = turn.purpose else { return None };
            Some((block, turn.daa, claim))
        })
    }

    // The pinned notice and both fees survived in the selected snapshot.
    // Keep their identity even if their signed carrier has been pruned.
    // Never create a spendable turn or claim an incoming acceptance here.
    pub(super) fn cleared_archive(&mut self, delivery: Hash64, source: Hash64) -> io::Result<()> {
        if self.has_turn(source) {
            return Err(invalid("archived notice overlaps a retained turn"));
        }
        let (turn, _) = self.turns.get_mut(&delivery).ok_or_else(|| invalid("missing notice delivery"))?;
        let Purpose::Delivery(claim) = turn.purpose else {
            return Err(invalid("archived notice lacks a distinct delivery"));
        };
        turn.purpose = Purpose::ClearedArchive { claim, source };
        Ok(())
    }

    pub(super) fn resolved_notices(&self) -> impl Iterator<Item = (Hash64, Hash64)> + Clone + '_ {
        self.turns.iter().filter_map(|(&block, (turn, _))| match turn.purpose {
            Purpose::ResolvedNotice(claim) => Some((claim, block)),
            Purpose::ClearedArchive { claim, source } => Some((claim, source)),
            _ => None,
        })
    }

    pub(super) fn remember_as(
        &mut self,
        block: Hash64,
        daa: u64,
        main: Leg,
        reference: Option<Leg>,
        purpose: Purpose,
    ) -> io::Result<()> {
        let mut turn = Turn::new(daa, main, reference)?;
        turn.purpose = purpose;
        if self.turns.contains_key(&block) {
            return Err(invalid("two material payments in the same selected block"));
        }
        let held = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, Slot>() as u64)
            .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        let slot = self.turns.entry(block).or_insert((turn, held));
        if let Some(held) = &slot.1 {
            held.materialized_v1();
        }
        Ok(())
    }

    // All Claims share a single UTXO namespace. Index each actual
    // payment once, independently of Claim, coordinate and read order.
    pub(super) fn connect(
        &mut self,
        floor: u64,
        parent: impl FnOnce() -> io::Result<Hash64>,
        visit: impl FnOnce(&mut FundedTurn<'_>) -> io::Result<()>,
    ) -> io::Result<()> {
        type Origin = (Hash64, Hash64);
        let count = self
            .turns
            .values()
            .try_fold(0usize, |n, (t, _)| n.checked_add(1 + usize::from(t.reference.is_some())))
            .ok_or_else(|| invalid("material change count overflow"))?;
        let bytes = count.checked_mul(size_of::<Origin>()).ok_or_else(|| invalid("material change index overflow"))?;
        let lease = if count != 0 {
            reserve_native_pending_requests_v1(bytes as u64).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?
        } else {
            None
        };
        let mut origins = Vec::<Origin>::new();
        origins.try_reserve_exact(count).map_err(|_| io::ErrorKind::OutOfMemory)?;
        for (&block, (turn, _)) in &self.turns {
            origins.extend(std::iter::once(turn.main).chain(turn.reference).map(|leg| (leg.id, block)));
        }
        if let Some(held) = &lease {
            held.materialized_v1();
        }
        origins.sort_unstable();
        if origins.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(invalid("duplicate material producer across Claims"));
        }
        let producer = |id| origins.binary_search_by_key(&id, |pair| pair.0).ok().map(|i| origins[i].1);
        if origins.is_empty() && self.archived.0.is_empty() && self.related.is_none() {
            return Ok(());
        }
        // Only read the pinned header, once. Its security parent pays
        // on the incoming checkpoint edge, even across a DAA jump.
        // Never fetch a discarded parent delta or infer a payment from
        // the declaration. A later physical removal must match it.
        let boundary = (!self.archived.0.is_empty()).then(parent).transpose()?;
        let archive = std::mem::take(&mut self.archived).0;
        let earliest = |leg: &ArchivedLeg| if Some(leg.block) == boundary { floor } else { leg.daa };
        // A quiet turn can be the only later witness to a response
        // handoff. Join its frozen pair before dropping the origins.
        // This supplements the independent live/spent check at the
        // observation itself, including its selected order at tied DAA.
        visit(&mut |at, daa, payer, points, amounts| {
            for (point, gross) in points.into_iter().zip(amounts) {
                let id = point.transaction_id;
                if let Some(block) = producer(id) {
                    let (turn, _) = self.turns.get_mut(&block).ok_or_else(|| invalid("missing material change producer"))?;
                    let (i, leg) = turn.leg(id).ok_or_else(|| invalid("missing material change leg"))?;
                    if at == block || daa < turn.daa || !leg.provides(point, payer, gross) {
                        return Err(invalid("funded supplier turn differs from its material change"));
                    }
                    turn.observed_by[i] = Some(turn.observed_by[i].map_or(daa, |old| old.min(daa)));
                } else if let Some(saved) = archive.get(&id) {
                    if at == saved.block || daa < earliest(saved) || !saved.leg.provides(point, payer, gross) {
                        return Err(invalid("funded supplier turn differs from archived material change"));
                    }
                } else if let Some(sources) = &mut self.related {
                    sources.observe(at, daa, point, payer, gross)?;
                }
            }
            Ok(())
        })?;
        for saved in archive.values() {
            let debit = saved.leg;
            if producer(debit.id).is_some() || producer(debit.input.transaction_id).is_some() || saved.daa > floor {
                return Err(invalid("archived material payment conflicts with the retained suffix"));
            }
            if let Some(prior) = archive.get(&debit.input.transaction_id) {
                if Some(prior.block) == boundary || prior.daa > saved.daa || prior.blue >= saved.blue {
                    return Err(invalid("archived material change does not precede the later charge"));
                }
                prior.link(debit)?;
            }
        }
        for (&block, (turn, _)) in &mut self.turns {
            for (index, debit) in std::iter::once(turn.main).chain(turn.reference).enumerate() {
                let id = debit.input.transaction_id;
                if let Some(earlier) = producer(id) {
                    if earlier == block || debit.input.index != 0 {
                        return Err(invalid("material change has no distinct prior turn"));
                    }
                    turn.prior[index] = Some(Prior::Retained(earlier));
                } else if let Some(prior) = archive.get(&id) {
                    prior.link(debit)?;
                    turn.prior[index] = Some(Prior::Archived { from: earliest(prior), through: floor });
                }
            }
        }
        Ok(())
    }

    // The walk is newest first. Pass the observed creation DAA back to
    // the producer only after the complete spending edge authenticated.
    fn require_changes(&mut self, turn: Turn) -> io::Result<()> {
        self.require_origins(&turn, turn.spent)
    }

    fn require_origins(&mut self, turn: &Turn, creation: [Option<u64>; 2]) -> io::Result<()> {
        for (i, debit) in std::iter::once(turn.main).chain(turn.reference).enumerate() {
            let created = creation[i].ok_or_else(|| invalid("missing material input origin"))?;
            let Some(Prior::Retained(block)) = turn.prior[i] else {
                if turn.prior[i].is_none()
                    && let Some(origins) = &mut self.related
                {
                    origins.remember(debit, Some(created))?;
                }
                continue;
            };
            let (prior, _) = self.turns.get_mut(&block).ok_or_else(|| invalid("material change source is not earlier"))?;
            let (index, producer) = prior.leg(debit.input.transaction_id).ok_or_else(|| invalid("material change source differs"))?;
            if !producer.funds(debit) || !matches!(prior.change[index], Change::Unclaimed) {
                return Err(invalid("material change reused twice or with a different amount or owner"));
            }
            prior.change[index] = Change::Required(created);
        }
        Ok(())
    }

    // Join the two checked tip inputs without claiming a debit or
    // accepting the tip's own change as a spendable output.
    pub(super) fn unspent_tip(&mut self, tip: Hash64, inputs: &TipInputs) -> io::Result<()> {
        if let Some((turn, _lease)) = self.turns.remove(&tip) {
            if turn.observed_by.iter().any(Option::is_some) {
                return Err(invalid("supplier observation uses unaccepted tip change"));
            }
            let mut creation = [None; 2];
            for (i, expected) in [Some(turn.main), turn.reference].into_iter().enumerate() {
                match (expected, inputs[i]) {
                    (None, None) => (),
                    (Some(leg), Some((actual, daa, reward)))
                        if actual == leg && daa <= turn.daa && prior_matches(turn.prior[i], daa, reward) =>
                    {
                        creation[i] = Some(daa);
                    }
                    _ => return Err(invalid("unspent tip input differs from the selected material history")),
                }
            }
            self.require_origins(&turn, creation)?;
        }
        Ok(())
    }

    pub(super) fn edge(
        &mut self,
        vp: &VirtualStateProcessor,
        state: &super::PalwChainStateV2,
        child: Hash64,
        parent: Hash64,
        payouts: Option<PayoutAdditions>,
    ) -> io::Result<()> {
        if let Some(sources) = &mut self.related {
            sources.reach(child)?;
        }
        let (turn, _lease, related) = if let Some((turn, lease)) = self.turns.remove(&parent) {
            (Some(turn), lease, false)
        } else if let Some(sources) = &mut self.related {
            (sources.open(vp, state, parent)?, None, true)
        } else {
            (None, None, false)
        };
        if turn.is_none() && payouts.is_none() {
            return Ok(());
        }
        let link = vp.with_accepted_link_inner_v1(child, |link, accepted| {
            if link.parent() != parent || link.block() != child || parent == child {
                return Err(invalid("wrong Court settlement edge"));
            }
            if let Some(turn) = &turn {
                turn.accepted(parent, accepted)?;
            }
            if let Some(batch) = &payouts {
                let profile = vp.native_redemption_params_v33.isolated_gc2_profile().ok_or(io::ErrorKind::Unsupported)?;
                if !kaspa_consensus_core::palw_autonomous_income::credit::included_in(
                    accepted, profile.manifest().history, batch.transaction(), Some((parent, 0)),
                )? {
                    return Err(invalid("missing accepted Court payout coinbase"));
                }
            }
            Ok(link)
        })?;
        let daa = vp.headers_store.get_daa_score(child).map_err(reader_store_io_error)?;
        let checked = vp.reopen_debits_v3(
            link, daa, None, PaidEdge { turn, payouts },
            |edge, removed, point, coin| edge.observe(daa, removed, point, coin),
            PaidEdge::finish,
        )?;
        // An external producer is an input witness only. Never follow
        // its inputs recursively or credit its costs to the subject.
        if !related && let Some(turn) = checked {
            self.require_changes(turn)?;
        }
        Ok(())
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if !self.turns.is_empty() {
            return Err(invalid("material settlement left the selected history"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
        mldsa87_primitives::p2pkh_mldsa87_spk,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutput},
    };
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn fixture(n: u32) -> Leg {
        paid(n, TransactionOutpoint::new(h(42), n), 11, h(5))
    }
    fn paid(n: u32, p: TransactionOutpoint, change: u64, payer: Hash64) -> Leg {
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(p, vec![], 0, 1)],
            vec![TransactionOutput::new(change, p2pkh_mldsa87_spk(&payer.as_bytes()))],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            n.to_be_bytes().to_vec(),
        );
        Leg::read(n as usize, &tx, MaterialPayment { transaction: tx.id(), input: p, payer, fee: 3 }).unwrap()
    }
    fn single(leg: Leg, daa: u64) -> TipInputs {
        [Some((leg, daa, false)), None]
    }

    fn coin(daa: u64) -> UtxoEntry {
        UtxoEntry::new(14, p2pkh_mldsa87_spk(&h(5).as_bytes()), daa, false)
    }

    #[test]
    fn pruned_capacity_notice_keeps_both_conflict_checks_without_a_physical_turn() {
        let mut trail = Trail::default();
        let (claim, source, delivery) = (h(9), h(4), h(5));
        let main = fixture(2);
        trail.remember_as(delivery, 12, main, None, Purpose::Delivery(claim)).unwrap();
        trail.remember(h(8), 12, fixture(3), None).unwrap();
        assert!(trail.cleared_archive(h(8), source).is_err());
        assert!(trail.cleared_archive(delivery, h(8)).is_err());
        assert!(trail.cleared_archive(delivery, delivery).is_err());
        trail.cleared_archive(delivery, source).unwrap();
        assert!(trail.cleared_archive(delivery, h(7)).is_err());
        assert_eq!(trail.resolved_notices().collect::<Vec<_>>(), vec![(claim, source)]);
        assert!(trail.next_delivery(None).is_none());
        assert!(!trail.has_turn(source));
        assert_eq!(trail.turns.len(), 2);
        let (mut turn, _lease) = trail.turns.remove(&delivery).unwrap();
        turn.observe(12, true, main.input, coin(11)).unwrap();
        turn.finish().unwrap();
    }

    #[test]
    fn resolved_capacity_pairs_enter_the_physical_trail_once_without_extending_the_delivery_search() {
        let mut trail = Trail::default();
        trail.remember(h(2), 11, fixture(1), None).unwrap();
        let mut carriers = [h(5), h(8)];
        carriers.sort_unstable();
        for (block, leg) in carriers.into_iter().zip([fixture(2), fixture(5)]) {
            trail.remember_as(block, 12, leg, None, Purpose::Delivery(h(9))).unwrap();
        }
        assert_eq!(trail.next_delivery(None), Some((carriers[0], 12, h(9))));
        let (main, extra) = (fixture(3), fixture(4));
        trail.remember_as(h(7), 12, main, Some(extra), Purpose::ResolvedNotice(h(9))).unwrap();
        assert!(trail.remember_as(h(7), 12, main, Some(extra), Purpose::ResolvedNotice(h(9))).is_err());
        assert_eq!(trail.next_delivery(Some(carriers[0])), Some((carriers[1], 12, h(9))));
        assert!(trail.next_delivery(Some(carriers[1])).is_none());
        assert_eq!(trail.resolved_notices().collect::<Vec<_>>(), vec![(h(9), h(7))]);
        let (mut turn, _lease) = trail.turns.remove(&h(7)).unwrap();
        turn.observe(12, true, main.input, coin(11)).unwrap();
        assert!(turn.finish().is_err());
        let mut both = Turn::new(12, main, Some(extra)).unwrap();
        both.observe(12, true, extra.input, coin(11)).unwrap();
        both.observe(12, true, main.input, coin(11)).unwrap();
        both.finish().unwrap();
    }

    #[test]
    fn court_payout_and_material_debit_must_both_exist_at_the_same_accepting_step() {
        let leg = fixture(2);
        let script = p2pkh_mldsa87_spk(&h(9).as_bytes());
        let tx = Transaction::new(
            0, vec![], vec![TransactionOutput::new(23, script.clone())], 0,
            kaspa_consensus_core::subnets::SUBNETWORK_ID_COINBASE, 0, vec![],
        );
        let point = TransactionOutpoint::new(tx.id(), 0);
        let edge = || PaidEdge {
            turn: Some(Turn::new(12, leg, None).unwrap()),
            payouts: Some(PayoutAdditions::drain(&tx, 1, Some(1)).unwrap()),
        };
        let output = |daa| UtxoEntry::new(23, script.clone(), daa, true);
        let mut debit_only = edge();
        debit_only.observe(13, true, leg.input, coin(12)).unwrap();
        assert!(debit_only.finish().is_err());
        let mut credit_only = edge();
        credit_only.observe(13, false, point, output(13)).unwrap();
        assert!(credit_only.finish().is_err());
        assert!(edge().observe(13, false, point, output(12)).is_err());
        let mut both = edge();
        both.observe(13, false, point, output(13)).unwrap();
        both.observe(13, true, leg.input, coin(12)).unwrap();
        assert!(both.finish().unwrap().is_some());
    }

    #[test]
    fn material_acceptance_requires_both_original_indices_in_the_security_parent() {
        let (a, b) = (fixture(2), fixture(4));
        let row = |l: Leg| AcceptedTxEntry { transaction_id: l.id, index_within_block: l.ordinal };
        let group = |i, legs: Vec<Leg>| MergesetBlockAcceptanceData {
            block_hash: h(i),
            accepted_transactions: legs.into_iter().map(row).collect(),
        };
        let t = Turn::new(12, a, Some(b)).unwrap();
        t.accepted(h(1), &vec![group(1, vec![a, b])]).unwrap();
        let mut shifted = b;
        shifted.ordinal = 3;
        for groups in [
            vec![group(1, vec![a]), group(2, vec![b])],
            vec![group(1, vec![a, b]), group(2, vec![b])],
            vec![group(2, vec![a, b])],
            vec![group(1, vec![a, shifted])],
        ] {
            assert!(t.accepted(h(1), &groups).is_err());
        }
    }

    #[test]
    fn physical_material_pair_cannot_use_the_following_clock_or_recreate_a_spent_input() {
        let (a, b) = (fixture(2), fixture(4));
        let new = || Turn::new(12, a, Some(b)).unwrap();
        let mut duplicate = b;
        duplicate.input = a.input;
        assert!(Turn::new(12, a, Some(duplicate)).is_err());
        let mut one = new();
        one.observe(13, true, a.input, coin(12)).unwrap();
        assert!(one.finish().is_err());
        assert!(new().observe(13, true, b.input, coin(13)).is_err());
        let mut t = new();
        t.observe(13, true, b.input, coin(11)).unwrap();
        assert!(t.observe(13, true, b.input, coin(11)).is_err());
        assert!(t.observe(13, false, b.input, coin(11)).is_err());
        t.observe(13, true, a.input, coin(12)).unwrap();
        t.finish().unwrap();
        let mut single = Turn::new(12, a, None).unwrap();
        single.observe(13, true, a.input, coin(10)).unwrap();
        single.finish().unwrap();
    }

    fn linked(next: Leg) -> io::Result<Trail> {
        let (a, b) = (fixture(2), fixture(4));
        let mut trail = Trail::default();
        trail.remember(h(8), 12, next, None).unwrap();
        trail.remember(h(7), 12, a, Some(b)).unwrap();
        trail.connect(10, || Ok(h(5)), |_| Ok(()))?;
        Ok(trail)
    }

    #[test]
    fn reused_reference_change_requires_its_exact_creation_and_later_physical_debit() {
        let (a, b) = (fixture(2), fixture(4));
        let change = TransactionOutpoint::new(b.id, 0);
        let next = paid(1, change, 8, h(5));
        let value = |amount, owner: Hash64, daa, reward| UtxoEntry::new(amount, p2pkh_mldsa87_spk(&owner.as_bytes()), daa, reward);
        let earlier = |created| {
            let mut trail = linked(next).unwrap();
            let (mut later, _lease) = trail.turns.remove(&h(8)).unwrap();
            later.observe(13, true, change, value(11, h(5), created, false)).unwrap();
            trail.require_changes(later.finish().unwrap()).unwrap();
            let (mut prior, _lease) = trail.turns.remove(&h(7)).unwrap();
            prior.observe(12, true, a.input, coin(11)).unwrap();
            prior.observe(12, true, b.input, coin(11)).unwrap();
            prior
        };
        // Both carrier clocks can tie. The main change may have netted
        // out, but the reference was spent on the following edge.
        assert!(earlier(12).finish().is_err());
        let mut ok = earlier(12);
        ok.observe(12, false, change, value(11, h(5), 12, false)).unwrap();
        ok.finish().unwrap();
        for wrong in [value(10, h(5), 12, false), value(11, h(6), 12, false), value(11, h(5), 11, false), value(11, h(5), 12, true)] {
            assert!(earlier(12).observe(12, false, change, wrong).is_err());
        }
        assert!(earlier(11).observe(12, false, change, value(11, h(5), 12, false)).is_err());
        let mut reversed = linked(next).unwrap();
        let _ = reversed.turns.remove(&h(7)).unwrap();
        assert!(reversed.unspent_tip(h(8), &single(next, 12)).is_err());
    }

    #[test]
    fn material_tip_reuse_keeps_the_prior_gross_required_without_claiming_a_tip_spend() {
        let change = TransactionOutpoint::new(fixture(4).id, 0);
        let mut trail = linked(paid(1, change, 8, h(5))).unwrap();
        trail.unspent_tip(h(8), &single(paid(1, change, 8, h(5)), 12)).unwrap();
        let (prior, _lease) = trail.turns.remove(&h(7)).unwrap();
        assert!(matches!(prior.change[1], Change::Required(12)));
        for bad in
            [paid(1, change, 9, h(5)), paid(1, change, 8, h(6)), paid(1, TransactionOutpoint::new(change.transaction_id, 1), 8, h(5))]
        {
            assert!(linked(bad).and_then(|mut trail| trail.unspent_tip(h(8), &single(bad, 12))).is_err());
        }
    }

    #[test]
    fn pending_tip_checks_both_physical_origins_without_making_a_payment() {
        let (a, b) = (fixture(2), fixture(4));
        let x = paid(1, TransactionOutpoint::new(a.id, 0), 8, h(5));
        let y = paid(3, TransactionOutpoint::new(b.id, 0), 8, h(5));
        let reopen = |inputs| {
            let mut trail = Trail::default();
            trail.archived.remember(a, h(6), 8, 45)?;
            trail.remember(h(7), 11, b, None)?;
            trail.remember(h(9), 14, x, Some(y))?;
            trail.connect(10, || Ok(h(6)), |_| Ok(()))?;
            trail.unspent_tip(h(9), &inputs)?;
            let (mut prior, _lease) = trail.turns.remove(&h(7)).unwrap();
            prior.observe(12, true, b.input, coin(10)).unwrap();
            let change = UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), 12, false);
            prior.observe(12, false, y.input, change).map_err(|_| invalid("wrong retained tip change"))?;
            prior.finish()?;
            trail.finish()
        };
        let main = Some((x, 10, false));
        let reference = Some((y, 12, false));
        for bad in [
            [None, reference],
            [main, None],
            [reference, main],
            [Some((x, 9, false)), reference],
            [Some((x, 11, false)), reference],
            [Some((x, 10, true)), reference],
            [main, Some((y, 12, true))],
            [main, Some((y, 11, false))],
            [main, Some((y, 13, false))],
        ] {
            assert!(reopen(bad).is_err());
        }
        reopen([main, reference]).unwrap();
    }

    #[test]
    fn single_claim_reverse_walk_binds_external_reference_change_to_its_selected_creation() {
        let (a, b) = (fixture(2), fixture(4));
        let point = TransactionOutpoint::new(b.id, 0);
        let value = |daa| UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), daa, false);
        let open = || {
            let mut trail = Trail::default();
            trail.scope(h(61));
            let mut later = Turn::new(12, paid(1, point, 8, h(5)), None).unwrap();
            later.observe(13, true, point, value(12)).unwrap();
            trail.require_changes(later.finish().unwrap()).unwrap();
            let sources = trail.related.as_mut().unwrap();
            let mut prior = Turn::new(11, a, Some(b)).unwrap();
            sources.attach(&mut prior).unwrap();
            assert!(matches!(prior.change, [Change::Unclaimed, Change::Required(12)]));
            prior.observe(12, true, a.input, coin(10)).unwrap();
            prior.observe(12, true, b.input, coin(10)).unwrap();
            prior
        };
        assert!(open().finish().is_err());
        assert!(open().observe(11, false, point, value(11)).is_err());
        let mut exact = open();
        exact.observe(12, false, point, value(12)).unwrap();
        exact.finish().unwrap();
    }

    #[test]
    fn single_claim_joins_only_spent_change_and_rejects_conflicting_external_receipts() {
        let producer = fixture(2);
        let input = TransactionOutpoint::new(producer.id, 0);
        let mut sources = related::Sources::new(h(61));
        let mut prior = Turn::new(10, producer, None).unwrap();
        sources.remember(paid(3, input, 8, h(5)), None).unwrap();
        sources.remember(paid(3, TransactionOutpoint::new(producer.id, 3), 8, h(5)), Some(12)).unwrap();
        sources.attach(&mut prior).unwrap();
        assert!(matches!(prior.change[0], Change::Unclaimed));
        for debit in [paid(3, input, 8, h(6)), paid(3, input, 7, h(5))] {
            let mut sources = related::Sources::new(h(61));
            sources.remember(debit, Some(12)).unwrap();
            assert!(sources.remember(debit, Some(12)).is_err());
            assert!(sources.attach(&mut prior).is_err());
        }
    }

    #[test]
    fn single_claim_unspent_external_pair_requires_both_creations_on_the_observed_edge() {
        let (a, b) = (fixture(2), fixture(4));
        let pair = [a, b].map(|l| TransactionOutpoint::new(l.id, 0));
        let open = |child, payer, values| {
            let mut trail = Trail::default();
            trail.scope(h(61));
            // No recorded spend by the subject. Its original quiet turn
            // is the sole link to the two external change outputs.
            trail.connect(10, || Ok(h(5)), |visit| visit(h(8), 12, payer, pair, values))?;
            let mut prior = Turn::new(12, a, Some(b))?;
            let sources = trail.related.as_mut().unwrap();
            sources.reach(child)?;
            sources.attach(&mut prior)?;
            Ok::<_, io::Error>(prior)
        };
        assert!(open(h(9), h(5), [11, 11]).is_err()); // later creation at tied DAA
        assert!(open(h(8), h(6), [11, 11]).is_err());
        assert!(open(h(8), h(5), [11, 12]).is_err());
        let change = |daa| UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), daa, false);
        let partial = || {
            let mut prior = open(h(8), h(5), [11, 11]).unwrap();
            assert!(matches!(prior.change, [Change::Unclaimed, Change::Unclaimed]));
            assert_eq!(prior.observed_by, [Some(12); 2]);
            prior.observe(12, true, a.input, coin(11)).unwrap();
            prior.observe(12, true, b.input, coin(11)).unwrap();
            prior.observe(12, false, pair[0], change(12)).unwrap();
            prior
        };
        assert!(partial().finish().is_err());
        assert!(partial().observe(13, false, pair[1], change(13)).is_err());
        let mut retry = partial();
        retry.observe(12, false, pair[1], change(12)).unwrap();
        retry.finish().unwrap();
    }

    #[test]
    fn single_claim_external_change_must_survive_every_quiet_turn_before_its_only_spend() {
        let source = fixture(3);
        let point = TransactionOutpoint::new(source.id, 0);
        let next = paid(1, point, 8, h(5));
        let open = || {
            let mut trail = Trail::default();
            trail.scope(h(61));
            trail
                .connect(
                    10,
                    || Ok(h(5)),
                    |visit| {
                        let pair = [TransactionOutpoint::new(h(80), 7), point];
                        visit(h(10), 15, h(5), pair, [7, 11])?;
                        visit(h(8), 12, h(5), pair, [7, 11])
                    },
                )
                .unwrap();
            trail.related.unwrap()
        };
        let producer = || Turn::new(12, source, None).unwrap();
        let mut late = open();
        late.reach(h(10)).unwrap();
        assert!(late.attach(&mut producer()).is_err());
        let mut spent = open();
        spent.reach(h(10)).unwrap();
        assert!(spent.remember(next, Some(12)).is_err());
        assert!(open().remember(next, Some(13)).is_err());
        // The original carrier can fall before this query's history.
        // The spending input must still agree with the observation.
        assert!(open().remember(paid(1, point, 8, h(6)), Some(10)).is_err());
        assert!(open().remember(paid(1, point, 7, h(5)), Some(10)).is_err());
        assert!(open().observe(h(11), 16, point, h(5), 12).is_err());
        let mut valid = open();
        valid.remember(next, Some(12)).unwrap();
        valid.reach(h(10)).unwrap();
        valid.reach(h(8)).unwrap();
        let mut original = producer();
        valid.attach(&mut original).unwrap();
        assert_eq!(original.observed_by, [Some(12), None]);
        assert!(matches!(original.change[0], Change::Required(12)));
    }

    #[test]
    fn different_claims_share_one_material_change_even_when_read_in_reverse() {
        let producer = fixture(3);
        let input = TransactionOutpoint::new(producer.id, 0);
        let next = paid(1, input, 8, h(5));
        for reverse in [true, false] {
            let mut rows = [(h(20), producer), (h(10), next)];
            if reverse {
                rows.reverse();
            }
            let mut trail = Trail::default();
            for (block, leg) in rows {
                trail.remember(block, 12, leg, None).unwrap();
            }
            trail.connect(10, || Ok(h(5)), |_| Ok(())).unwrap();
            trail.unspent_tip(h(10), &single(next, 12)).unwrap();
            assert!(matches!(trail.turns[&h(20)].0.change[0], Change::Required(12)));
        }
        let mut duplicate = Trail::default();
        duplicate.remember(h(1), 12, producer, None).unwrap();
        duplicate.remember(h(2), 12, producer, None).unwrap();
        assert!(duplicate.connect(10, || Ok(h(5)), |_| Ok(())).is_err());
        let mut twice = Trail::default();
        twice.remember(h(1), 12, producer, None).unwrap();
        twice.remember(h(2), 12, next, None).unwrap();
        twice.remember(h(3), 12, paid(2, input, 8, h(5)), None).unwrap();
        twice.connect(10, || Ok(h(5)), |_| Ok(())).unwrap();
        twice.unspent_tip(h(3), &single(paid(2, input, 8, h(5)), 12)).unwrap();
        let (mut second, _lease) = twice.turns.remove(&h(2)).unwrap();
        let coin = UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), 12, false);
        second.observe(12, true, input, coin).unwrap();
        assert!(twice.require_changes(second.finish().unwrap()).is_err());
    }

    #[test]
    fn funded_turn_requires_the_original_change_even_without_a_later_response() {
        let (main, reference) = (fixture(2), fixture(4));
        let point = TransactionOutpoint::new(reference.id, 0);
        let pair = [TransactionOutpoint::new(h(82), 4), point];
        let start = |points, owner, gross| {
            let mut trail = Trail::default();
            trail.remember(h(7), 12, main, Some(reference))?;
            trail.connect(
                10,
                || Ok(h(5)),
                |observe| {
                    observe(h(9), 16, h(5), pair, [21, 11])?;
                    observe(h(8), 13, owner, points, [21, gross])
                },
            )?;
            Ok::<_, io::Error>(trail)
        };
        let open = || start(pair, h(5), 11).unwrap();
        assert!(open().unspent_tip(h(7), &[Some((main, 11, false)), Some((reference, 11, false))]).is_err());
        assert!(start(pair, h(6), 11).is_err());
        assert!(start(pair, h(5), 12).is_err());
        assert!(start([pair[0], TransactionOutpoint::new(reference.id, 1)], h(5), 11).is_err());
        let prior = || {
            let (mut turn, _lease) = open().turns.remove(&h(7)).unwrap();
            turn.observe(13, true, main.input, coin(11)).unwrap();
            turn.observe(13, true, reference.input, coin(11)).unwrap();
            turn
        };
        let change = |daa| UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), daa, false);
        assert!(prior().finish().is_err());
        assert!(prior().observe(14, false, point, change(14)).is_err());
        let mut valid = prior();
        valid.observe(13, false, point, change(13)).unwrap();
        valid.finish().unwrap();
    }

    #[test]
    fn quiet_turns_do_not_spend_or_reassign_retained_or_archived_response_change() {
        let (a, b) = (fixture(2), fixture(4));
        let points = [a, b].map(|leg| TransactionOutpoint::new(leg.id, 0));
        let audit = |owner| {
            let mut trail = Trail::default();
            trail.archived.remember(a, h(6), 8, 27)?;
            trail.remember(h(7), 12, b, None)?;
            trail.remember(h(10), 16, paid(1, points[0], 8, h(5)), Some(paid(3, points[1], 8, h(5))))?;
            trail.connect(
                10,
                || Ok(h(5)),
                |observe| {
                    observe(h(8), 13, owner, points, [11, 11])?;
                    observe(h(9), 15, h(5), points, [11, 11])
                },
            )?;
            trail.unspent_tip(
                h(10),
                &[Some((paid(1, points[0], 8, h(5)), 10, false)), Some((paid(3, points[1], 8, h(5)), 13, false))],
            )?;
            let (mut producer, _lease) = trail.turns.remove(&h(7)).unwrap();
            producer.observe(13, true, b.input, coin(11)).unwrap();
            producer.observe(13, false, points[1], UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), 13, false)).unwrap();
            producer.finish()?;
            trail.finish()
        };
        audit(h(5)).unwrap();
        assert!(audit(h(6)).is_err());
    }

    #[test]
    fn archived_material_change_checks_owner_and_creation_range_without_a_new_drain() {
        let source = fixture(4);
        let point = TransactionOutpoint::new(source.id, 0);
        let trail = |next| {
            let mut trail = Trail::default();
            trail.remember(h(9), 12, next, None)?;
            trail.archived.remember(source, h(6), 8, 45)?;
            trail.connect(10, || Ok(h(5)), |_| Ok(()))?;
            Ok::<_, io::Error>(trail)
        };
        let next = paid(1, point, 8, h(5));
        for created in [7, 8, 10, 11] {
            let mut t = trail(next).unwrap();
            let (mut turn, _lease) = t.turns.remove(&h(9)).unwrap();
            let coin = UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), created, false);
            let result = turn.observe(13, true, point, coin);
            if !(8..=10).contains(&created) {
                assert!(result.is_err());
                continue;
            }
            result.unwrap();
            t.require_changes(turn.finish().unwrap()).unwrap();
            t.finish().unwrap();
        }
        assert!(trail(paid(1, point, 9, h(5))).is_err());
        assert!(trail(paid(1, point, 8, h(6))).is_err());
        let mut reversed = Trail::default();
        reversed.archived.remember(source, h(6), 8, 45).unwrap();
        reversed.archived.remember(next, h(7), 8, 44).unwrap();
        assert!(reversed.connect(10, || Ok(h(5)), |_| Ok(())).is_err());
        let mut twice = Trail::default();
        twice.archived.remember(source, h(6), 8, 45).unwrap();
        twice.archived.remember(next, h(7), 8, 46).unwrap();
        twice.remember(h(9), 12, paid(2, point, 8, h(5)), None).unwrap();
        assert!(twice.connect(10, || Ok(h(5)), |_| Ok(())).is_err());
    }

    #[test]
    fn archived_security_parent_change_is_created_at_the_checkpoint_not_the_carrier() {
        let source = fixture(4);
        let point = TransactionOutpoint::new(source.id, 0);
        let debit = paid(1, point, 8, h(5));
        let open = || {
            let mut trail = Trail::default();
            trail.archived.remember(source, h(6), 8, 45).unwrap();
            trail
        };
        let mut missing = open();
        let err = missing.connect(10, || Err(io::ErrorKind::WouldBlock.into()), |_| Ok(())).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        missing.connect(10, || Ok(h(6)), |_| Ok(())).unwrap();
        Trail::default().connect(10, || panic!("no archived legs"), |_| Ok(())).unwrap();
        for created in [8, 9, 10, 11] {
            let mut trail = open();
            trail.remember(h(9), 12, fixture(2), Some(debit)).unwrap();
            trail.connect(10, || Ok(h(6)), |_| Ok(())).unwrap();
            let (mut turn, _lease) = trail.turns.remove(&h(9)).unwrap();
            let change = UtxoEntry::new(11, p2pkh_mldsa87_spk(&h(5).as_bytes()), created, false);
            let result = turn.observe(13, true, point, change);
            if created != 10 {
                assert!(result.is_err());
                continue;
            }
            result.unwrap();
            turn.observe(13, true, fixture(2).input, coin(11)).unwrap();
            trail.require_changes(turn.finish().unwrap()).unwrap();
            trail.finish().unwrap();
        }
        let observe =
            |block, daa| open().connect(10, || Ok(h(6)), |visit| visit(block, daa, h(5), [fixture(2).input, point], [14, 11]));
        assert!(observe(h(7), 9).is_err());
        observe(h(8), 10).unwrap();
        // No pre-checkpoint charge can spend this change, even if
        // clocks tie and the purported consumer has a higher blue score.
        let mut tied = open();
        tied.archived.remember(debit, h(7), 8, 46).unwrap();
        assert!(tied.connect(8, || Ok(h(6)), |_| Ok(())).is_err());
    }

    #[test]
    fn only_the_uncommitted_snapshot_tip_may_retain_a_pre_spend_material_turn() {
        let trial = || {
            let mut t = Trail::default();
            t.remember(h(7), 10, fixture(1), None).unwrap();
            t
        };
        let mut tip = trial();
        tip.unspent_tip(h(7), &single(fixture(1), 10)).unwrap();
        tip.finish().unwrap();
        let mut different = trial();
        different.unspent_tip(h(8), &[None; 2]).unwrap();
        assert!(different.finish().is_err());
        assert!(trial().finish().is_err());
        assert!(trial().remember(h(7), 10, fixture(2), None).is_err());
    }
}
