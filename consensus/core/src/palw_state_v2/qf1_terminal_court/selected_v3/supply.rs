//! Mirror only the signed supplier's actual paid material coordinates. A
//! selected request is neither a PublicationReceipt nor evidence of default.
//! Preserve supply debts independently of a missed publication or refutation.
use super::super::{
    MATERIAL_PAYMENT, MaterialPayment, OPENING_REPLY, PanelMaterialCase, REFERENCE_PAYMENT, REQUEST_AT, REQUEST_SUPPLIER,
    REQUEST_TURN, SUPPLIER_DEFAULT, SUPPLIER_TERMS, SupplierTerms, material_key, opening_part_key, public_key,
};
use super::*;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};
use crate::palw_state_v2::PalwBondKeyV2;
use crate::tx::TransactionOutpoint;

mod direct;
mod exhaustion;
mod fee_index;
pub(super) mod funding;
mod payments;
mod retained;
mod spent;
pub(super) use spent::{Spent, check_carried, check_fee_sources, check_proposed};

const KIND: u8 = b'M';
fn prefix(claim: Hash64) -> Vec<u8> {
    key(KIND, claim)
}
fn index(claim: Hash64, actor: Hash64) -> Vec<u8> {
    [prefix(claim).as_slice(), actor.as_byte_slice()].concat()
}
pub(super) fn is_row(k: &[u8]) -> bool {
    k.len() == 137 && k.starts_with(court::TAG) && k[8] == KIND
}
pub(super) fn scan<R: io::Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    type Time = (Hash64, u64, u64);
    type Fees = (MaterialPayment, Option<MaterialPayment>);
    <((Hash64, PalwBondKeyV2, u64), u64, Time, Fees, Option<(Time, Fees)>, Option<Time>)>::scan_native_wire_v1(frame)
}
type Debit = (Hash64, TransactionOutpoint, Hash64, u64);
type Charges = (Debit, Option<Debit>);
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Duty {
    owner: (Hash64, PalwBondKeyV2, u64),
    deadline: u64,
    request: Observed,
    paid: Charges,
    reply: Option<(Observed, Charges)>,
    inconclusive: Option<Observed>,
}
fn get<T: BorshDeserialize>(route: &Route, k: Vec<u8>) -> io::Result<Option<T>> {
    route.aux.get(&(TABLE, k)).map(|bytes| borsh::from_slice(bytes)).transpose()
}
fn debit(p: MaterialPayment) -> io::Result<Debit> {
    if p.transaction == Hash64::default() || p.payer == Hash64::default() || p.fee == 0 {
        return Err(invalid());
    }
    Ok((p.transaction, p.input, p.payer, p.fee))
}
fn charges(route: &Route, block: Hash64) -> io::Result<Charges> {
    let main = debit(get(route, public_key(MATERIAL_PAYMENT, block))?.ok_or_else(invalid)?)?;
    let reference = get(route, public_key(REFERENCE_PAYMENT, block))?.map(debit).transpose()?;
    if reference.is_some_and(|other| main.0 == other.0 || main.1 == other.1) {
        return Err(invalid());
    }
    Ok((main, reference))
}

impl Duty {
    fn advance(&mut self, now: Observed, answer: Option<(Observed, Charges)>, lock: u64) -> io::Result<()> {
        if !now.follows(self.request)
            || self.request.ms >= lock
            || self.request.daa >= self.deadline
            || self.reply.is_some() && self.inconclusive.is_some()
        {
            return Err(invalid());
        }
        match (self.reply, answer) {
            (None, Some((at, fees)))
                if self.inconclusive.is_none()
                    && at == now
                    && at.ms <= lock
                    && at.daa < self.deadline
                    && at.block != self.request.block =>
            {
                self.reply = Some((at, fees))
            }
            (Some(old), Some(replay)) if old == replay && now.follows(old.0) => {}
            (None, None) => {
                if let Some(cut) = self.inconclusive {
                    if cut.ms < lock || !now.follows(cut) {
                        return Err(invalid());
                    }
                } else if now.ms >= lock {
                    self.inconclusive = Some(now);
                }
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

fn actors<'a>(route: &'a Route, claim: Hash64) -> impl Iterator<Item = io::Result<Hash64>> + 'a {
    let pre = public_key(REQUEST_SUPPLIER, claim);
    // Bound the list before allocating even when reading an untrusted page.
    let bound = super::super::local_evidence_contract(route, claim)
        .filter(|(p, _)| p.valid())
        .map_or(0, |(p, _)| u64::from(p.concurrent_cases) * u64::from(p.openings_per_case));
    route.aux.range((TABLE, pre.clone())..).take_while(move |((t, k), _)| *t == TABLE && k.starts_with(&pre)).enumerate().map(
        move |(n, ((_, k), _))| {
            if n as u64 >= bound {
                return Err(invalid());
            }
            k[72..].try_into().map(Hash64::from_bytes).map_err(|_| invalid())
        },
    )
}

// A marker and a fee do not supply the indexed record or its retained
// siblings. A late deposit, on the other hand, does not establish a reply.
pub(super) fn check_kept_reply(route: &Route, claim: Hash64, actor: Hash64) -> io::Result<()> {
    let case: PanelMaterialCase = get(route, material_key(claim, actor))?.ok_or_else(invalid)?;
    let opening = case.public_position(claim, actor).ok_or_else(invalid)?;
    let (record, path) = super::super::shared_openings::read(route, claim, opening).ok_or_else(invalid)?;
    let descriptor: Hash64 = get(route, public_key(super::super::WINNER_TRACE_DESCRIPTOR, claim))?.ok_or_else(invalid)?;
    let len = u16::try_from(record.len()).map_err(|_| invalid())?.to_be_bytes();
    let payload =
        [crate::palw_tb1::panel_material::REPLY_TAG.as_slice(), actor.as_byte_slice(), &len, record, path.as_slice()].concat();
    case.check_public_reply(claim, actor, Some(descriptor), &payload).ok_or_else(invalid)
}

fn derive(
    route: &Route,
    row: &Selected,
    actor: Hash64,
    prior: Option<Duty>,
    now: Observed,
    limits: court::Limits,
) -> io::Result<Duty> {
    let lock = limits.lock_ms;
    let claim = row.claim;
    let scoped = |tag: &[u8]| [tag, claim.as_byte_slice(), actor.as_byte_slice()].concat();
    let owner: (Hash64, PalwBondKeyV2, u64) = get(route, scoped(REQUEST_SUPPLIER))?.ok_or_else(invalid)?;
    let supplier: SupplierTerms = get(route, public_key(SUPPLIER_TERMS, claim))?.ok_or_else(invalid)?;
    let case: PanelMaterialCase = get(route, material_key(claim, actor))?.ok_or_else(invalid)?;
    let request = prior.map_or(now, |v| v.request);
    if !limits.within_outer_bound(request.ms, true)?
        || !request.follows(row.original)
        || owner.0 == Hash64::default()
        || (supplier.bond, supplier.lot) != (owner.1, owner.2)
        || supplier.principal == 0
        || case.request != request.block
        || case.deadline > supplier.max_until_exclusive
        || case.public_position(claim, actor).is_none()
        || get::<(Hash64, u64)>(route, scoped(REQUEST_AT))? != Some((request.block, request.daa))
        || route.aux.contains_key(&(TABLE, scoped(SUPPLIER_DEFAULT)))
    {
        return Err(invalid());
    }
    let mut duty = Duty {
        owner,
        deadline: case.deadline,
        request,
        paid: charges(route, request.block)?,
        reply: prior.and_then(|p| p.reply),
        inconclusive: prior.and_then(|p| p.inconclusive),
    };
    if prior.is_some_and(|old| old != duty) {
        return Err(invalid());
    }
    let answer = match (case.pending, get::<Hash64>(route, public_key(OPENING_REPLY, actor))?) {
        (true, None) => None,
        (false, Some(block)) => {
            let at = duty.reply.map_or(now, |r| r.0);
            if !limits.within_outer_bound(at.ms, false)?
                || block != at.block
                || !at.follows(request)
                || at.daa >= case.deadline
                || at.ms > lock
                || block == request.block
            {
                return Err(invalid());
            }
            if duty.reply.is_none() {
                check_kept_reply(route, claim, actor)?;
            }
            Some((at, charges(route, at.block)?))
        }
        _ => return Err(invalid()),
    };
    duty.advance(now, answer, lock)?;
    if duty.reply.is_none() && duty.inconclusive != row.locked {
        return Err(invalid());
    }
    Ok(duty)
}

pub(super) fn observe(
    builder: &mut TransitionBuilder<'_>,
    row: &Selected,
    now: Observed,
    limits: court::Limits,
    spent: &mut Spent,
) -> Result<Option<court::FailureRecord>, Error> {
    let bad = || mismatch(invalid());
    let route = builder.state.kernel_route.as_ref().ok_or_else(bad)?;
    let list = actors(route, row.claim).collect::<io::Result<Vec<_>>>().map_err(mismatch)?;
    let mut account = Account::default();
    for actor in list {
        let route = builder.state.kernel_route.as_ref().ok_or_else(bad)?;
        let k = index(row.claim, actor);
        let prior = get(route, k.clone()).map_err(mismatch)?;
        let next = derive(route, row, actor, prior, now, limits).map_err(mismatch)?;
        if prior.is_none() && builder.state.qf1_supplier_liability(row.claim) != Some(next.owner) {
            return Err(bad());
        }
        account.record(actor, next).map_err(mismatch)?;
        if prior != Some(next) {
            payments::check_coordinate(route, &builder.entries, builder.entries.len(), row.claim, actor, prior, next)
                .map_err(origin::failure)?;
            builder.write_kernel_row_encoded_v1(TABLE, &k, Some(&next))?;
        }
    }
    account.finish(builder.state.kernel_route.as_ref().ok_or_else(bad)?, row, Some(now)).map_err(origin::failure)?;
    retained::check_turns(&builder.state, row.claim, now, &account.receipts, &builder.entries).map_err(origin::failure)?;
    spent.edge(&account.receipts, now, row.original).map_err(origin::failure)?;
    // Missing local working space to re-open a journal is retryable.
    liability::current(builder.state.kernel_route.as_ref().ok_or_else(bad)?, row, limits, Some(now), &mut account.receipts)
        .map_err(origin::failure)?;
    Ok(account.receipts.failure)
}

pub(super) fn check_snapshot(route: &Route, row: &Selected, limits: court::Limits, spent: &mut Spent) -> io::Result<(usize, bool)> {
    let mut account = Account::default();
    for actor in actors(route, row.claim) {
        let actor = actor?;
        let duty: Duty = get(route, index(row.claim, actor))?.ok_or_else(invalid)?;
        let now = duty.inconclusive.or(duty.reply.map(|p| p.0)).unwrap_or(duty.request);
        if derive(route, row, actor, Some(duty), now, limits)? != duty {
            return Err(invalid());
        }
        account.record(actor, duty)?;
    }
    account.finish(route, row, None)?;
    spent.append_snapshot(route, row.claim, &account.receipts)?;
    liability::current(route, row, limits, None, &mut account.receipts)?;
    Ok((account.receipts.duties.len(), account.receipts.responses.ok_or_else(invalid)?.held))
}

// Check each touched GC2 stock once. A late deposit can replace an
// outstanding reservation without changing the supplier journal at all.
// Deletions alone may be the legitimate bulk release after retention.
pub(super) fn check_material_changes(route: &Route, entries: &[Entry], now: Observed, spent: &mut Spent) -> io::Result<()> {
    use super::super::{OPENING_BYTES, OPENING_COUNT, OPENING_PART, shared_openings, shared_parameters};
    let tags = [OPENING_BYTES, OPENING_PART, shared_openings::RECORD, shared_openings::NODE, shared_parameters::LINK];
    let mut checked = BTreeSet::new();
    let notice = exhaustion::written(route, entries, now.block, now.daa, true)?;
    if let Some((claim, fees)) = notice {
        spent.deposit(route, claim, fees)?;
    }
    let mut deposited = notice.is_some();
    for (i, entry) in entries.iter().enumerate() {
        let Entry::KernelRouteRow { table: TABLE, key: k, old, new: Some(bytes) } = entry else { continue };
        if !tags.iter().any(|tag| k.starts_with(tag.as_slice())) {
            continue;
        }
        let Some(id) = k.get(8..72) else { continue };
        let claim = Hash64::from_bytes(id.try_into().map_err(|_| invalid())?);
        if !route.aux.contains_key(&(TABLE, key(CLAIM, claim))) {
            continue;
        }
        if checked.insert(claim) {
            shared_openings::check_gc2_material_bytes(route, claim)?;
        }
        if !k.starts_with(shared_openings::RECORD) {
            continue;
        }
        if old.is_some() || route.aux.get(&(TABLE, k.clone())) != Some(bytes) {
            return Err(invalid());
        }
        let actor = shared_openings::record_position(k).ok_or_else(invalid)?.key(claim);
        let owner = [REQUEST_SUPPLIER.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
        let duty = if route.aux.contains_key(&(TABLE, owner)) {
            let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
            if let Some((reply, _)) = duty.reply {
                // derive and check_coordinate own the timely paid response.
                if reply != now {
                    return Err(invalid());
                }
                continue;
            }
            Some(duty)
        } else {
            // A first direct opening creates an already closed native case.
            // Other unassigned requests retain their own response contract.
            let request = [REQUEST_AT.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
            if let Some((block, daa)) = get::<(Hash64, u64)>(route, request)? {
                let case: PanelMaterialCase = get(route, material_key(claim, actor))?.ok_or_else(invalid)?;
                if case.request != block || block == now.block || daa > now.daa {
                    return Err(invalid());
                }
                continue;
            }
            None
        };
        // One direct payload per block, even if a paid request covered
        // several coordinates. Reopen the physical bytes as evidence only.
        if deposited {
            return Err(invalid());
        }
        if duty.is_none() && !route.aux.contains_key(&(TABLE, public_key(OPENING_COUNT, claim))) {
            return Err(invalid());
        }
        let fees = payments::deposit(route, entries, i, claim, actor, duty, now)?;
        check_kept_reply(route, claim, actor)?;
        spent.deposit(route, claim, fees)?;
        deposited = true;
    }
    Ok(())
}

pub(super) fn replay(state: &State, delta: &PalwStateDeltaV2, now: Observed) -> io::Result<()> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let mut native_fees = None;
    let mut spent = Spent::default();
    let mut writes = BTreeMap::new();
    for (i, e) in delta.entries.iter().enumerate() {
        if let Entry::KernelRouteRow { table: TABLE, key: k, old, new } = e
            && (is_row(k) || k.len() == 73 && k.starts_with(court::TAG) && k[8] == CLAIM)
        {
            if new.is_none()
                || route.aux.get(&(TABLE, k.clone())) != new.as_ref()
                || writes.insert(k.clone(), (i, old.as_deref())).is_some()
            {
                return Err(invalid());
            }
        }
    }
    for (reservation, _) in rows(route, ACTIVE) {
        let Some(claim) = read::<Hash64>(route, ISSUED, reservation)? else { continue };
        let row = read::<Selected>(route, CLAIM, claim)?.ok_or_else(invalid)?;
        let mut account = Account::default();
        let (_, contract, slot) = registration_slot(route, reservation)?;
        let bounds = contract.limits;
        drop(contract);
        for actor in actors(route, claim) {
            let actor = actor?;
            let k = index(claim, actor);
            let duty: Duty = get(route, k.clone())?.ok_or_else(invalid)?;
            let prior = if let Some((i, old)) = writes.remove(&k) {
                let prior = old.map(borsh::from_slice::<Duty>).transpose()?;
                if prior == Some(duty) {
                    return Err(invalid());
                }
                payments::check_coordinate(route, &delta.entries, i, claim, actor, prior, duty)?;
                payments::NativeFees::bind(&mut native_fees, &delta.entries, i, now, claim, prior, duty)?;
                prior
            } else {
                Some(duty)
            };
            account.record(actor, duty)?;
            if derive(route, &row, actor, prior, now, bounds)? != duty {
                return Err(invalid());
            }
        }
        account.finish(route, &row, Some(now))?;
        retained::check_turns(state, claim, now, &account.receipts, &delta.entries)?;
        spent.edge(&account.receipts, now, row.original)?;
        liability::current(route, &row, bounds, Some(now), &mut account.receipts)?;
        let claim_write = writes.remove(&key(CLAIM, claim));
        if let Some(failure) = account.receipts.failure
            && allowance::check(state, claim, reservation, slot, failure.fixed.daa, now.daa)?
            && failure.fixed == now
            && slot.quote.limits.max_reward != 0
        {
            let (index, _) = claim_write.ok_or_else(invalid)?;
            allowance::check_return(state, reservation, slot.quote.limits.max_reward, &delta.entries[index + 1..])?;
        }
    }
    if !writes.is_empty() {
        return Err(invalid());
    }
    check_material_changes(route, &delta.entries, now, &mut spent)?;
    spent.check_edge(route, now)
}

#[derive(Default)]
struct Account {
    receipts: court::MaterialAccount,
    inputs: BTreeMap<PalwBondKeyV2, Hash64>,
}
impl Account {
    fn record(&mut self, actor: Hash64, duty: Duty) -> io::Result<()> {
        let (offence, bond, lot) = duty.owner;
        let accepted = court::MaterialDuty {
            offence,
            bond,
            lot,
            requested: duty.request,
            deadline_exclusive_daa: duty.deadline,
            reply: duty.reply.map(|r| r.0),
            inconclusive: duty.inconclusive,
        };
        if self.receipts.duties.insert(actor, accepted).is_some() {
            return Err(invalid());
        }
        self.record_fees(duty.request, duty.paid, false)?;
        if let Some((at, reply)) = duty.reply {
            self.record_fees(at, reply, true)?;
        }
        Ok(())
    }

    fn record_fees(&mut self, at: Observed, (charge, reference): Charges, response: bool) -> io::Result<()> {
        for (i, (tx, input, payer, amount)) in std::iter::once(charge).chain(reference).enumerate() {
            let paid =
                court::MaterialCharge { block: at.block, daa: at.daa, ms: at.ms, response, reference: i == 1, input, payer, amount };
            if self.inputs.insert(PalwBondKeyV2(input), tx).is_some_and(|prior| prior != tx)
                || self.receipts.charges.insert(tx, paid).is_some_and(|prior| response || prior != paid)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

impl State {
    pub fn gc2_court_material_account_v3(&self, claim: Hash64) -> io::Result<Option<court::MaterialAccount>> {
        let Some(row) = self.gc2_selected_court_v3(claim)? else { return Ok(None) };
        let route = self.kernel_route.as_ref().ok_or_else(invalid)?;
        let (_, contract, slot) = registration_slot(route, row.reservation)?;
        let limits = contract.limits;
        drop(contract);
        let now = Observed::new(self.last_point().ok_or_else(invalid)?, self)?;
        let mut account = Account::default();
        for actor in actors(route, claim) {
            let actor = actor?;
            let duty: Duty = get(route, index(claim, actor))?.ok_or_else(invalid)?;
            if derive(route, &row, actor, Some(duty), now, limits)? != duty {
                return Err(invalid());
            }
            account.record(actor, duty)?;
        }
        account.finish(route, &row, Some(now))?;
        liability::current(route, &row, limits, Some(now), &mut account.receipts)?;
        if let Some(failure) = account.receipts.failure {
            allowance::check(self, claim, row.reservation, slot, failure.fixed.daa, now.daa)?;
        }
        if row.locked.is_some() {
            // Preserve the independent retained signature and grant check
            // before exposing a locked account outside the native fold.
            self.visit_gc2_court_history_v3(claim, |_, _| Ok(()))?;
        }
        Ok(Some(account.receipts))
    }
}

/// Every pending coordinate must have its own terminal observation.  A
/// global counter alone would also clear independent or unbacked duties.
fn still_pending(account: &court::MaterialAccount, raw: &BTreeSet<Hash64>, recorded: Option<u64>) -> io::Result<bool> {
    if recorded.is_some_and(|n| n != raw.len() as u64)
        || account
            .duties
            .iter()
            .any(|(actor, d)| d.reply.is_none() != raw.contains(actor) || d.reply.is_some() && d.inconclusive.is_some())
    {
        return Err(invalid());
    }
    Ok(raw.iter().any(|actor| account.duties.get(actor).is_none_or(|d| d.inconclusive.is_none())))
}

pub(in crate::palw_state_v2::qf1_terminal_court) fn pending(state: &State, claim: Hash64) -> io::Result<bool> {
    let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
    let account = state.gc2_court_material_account_v3(claim)?.ok_or_else(invalid)?;
    let recorded = get::<u64>(route, public_key(super::super::MATERIAL_PENDING, claim))?;
    let pre = super::super::key(b'M', claim.as_byte_slice());
    let mut raw = BTreeSet::new();
    for ((_, key), bytes) in route.aux.range((TABLE, pre.clone())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(&pre)) {
        if bytes.len() == 80 {
            let _: (Hash64, u64, u64) = borsh::from_slice(bytes)?;
            continue;
        }
        let actor = Hash64::from_bytes(key[pre.len()..].try_into().map_err(|_| invalid())?);
        if borsh::from_slice::<PanelMaterialCase>(bytes)?.pending {
            raw.insert(actor);
        }
    }
    still_pending(&account, &raw, recorded)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn at(n: u64, ms: u64) -> Observed {
        Observed { block: h(n), daa: 45, ms }
    }
    fn charge(n: u64) -> Debit {
        (h(n), TransactionOutpoint { transaction_id: h(n + 200), index: 0 }, h(22), 30)
    }
    fn duty() -> Duty {
        Duty {
            owner: (h(3), PalwBondKeyV2(TransactionOutpoint { transaction_id: h(2), index: 1 }), 11),
            deadline: 90,
            request: at(4, 90),
            paid: (charge(51), Some(charge(52))),
            reply: None,
            inconclusive: None,
        }
    }

    #[test]
    fn selected_stock_checks_a_direct_record_even_without_a_supplier_journal_write() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_state_v2::qf1_terminal_court::{LOCAL_EVIDENCE_CONTRACT, shared_openings};
        use crate::palw_tb1::winner_capacity::LocalEvidencePolicy;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let claim = h(10);
        let policy = LocalEvidencePolicy {
            from_daa: 0,
            concurrent_cases: 1,
            openings_per_case: 4,
            parameter_pieces_per_case: 2,
            parallel_openings: 2,
        };
        let contract = public_key(LOCAL_EVIDENCE_CONTRACT, claim);
        route.aux.insert((TABLE, contract), borsh::to_vec(&(policy, h(11))).unwrap());
        let mut k = public_key(shared_openings::RECORD, claim);
        k.resize(shared_openings::RECORD_KEY_LEN, 0);
        route.aux.insert((TABLE, k.clone()), vec![1]);
        let added = [Entry::KernelRouteRow { table: TABLE, key: k.clone(), old: None, new: Some(vec![1]) }];
        // The same native key outside a selected GC2 Claim follows its own contract.
        check_material_changes(&route, &added, at(8, 99), &mut Spent::default()).unwrap();
        route.aux.insert((TABLE, key(CLAIM, claim)), Vec::new());
        assert!(check_material_changes(&route, &added, at(8, 99), &mut Spent::default()).is_err());
        route.aux.remove(&(TABLE, k.clone()));
        let released = [Entry::KernelRouteRow { table: TABLE, key: k, old: Some(vec![1]), new: None }];
        check_material_changes(&route, &released, at(9, 100), &mut Spent::default()).unwrap();
    }

    #[test]
    fn a_pinned_replacement_keeps_its_original_owner_and_request_payment_across_a_later_lock() {
        let before = duty();
        let mut later = before;
        let carrier = h(12);
        later.inconclusive = Some(at(14, 200));
        assert!(direct::same_request(before, later, carrier));
        assert!(direct::same_request(later, later, carrier));
        assert!(!direct::same_request(later, before, carrier));
        assert!(!direct::same_request(later, later, h(14)));
        assert!(!direct::same_request(before, later, before.request.block));
        let mut changed = later;
        changed.owner.2 += 1;
        assert!(!direct::same_request(before, changed, carrier));
        changed = later;
        changed.paid.1 = None;
        assert!(!direct::same_request(before, changed, carrier));
        changed = later;
        changed.reply = Some((at(12, 190), (charge(76), None)));
        assert!(!direct::same_request(before, changed, carrier));
    }

    #[test]
    fn a_late_direct_deposit_reopens_the_original_slot_and_spend_without_supplier_credit() {
        check_direct_deposit(true, |_, _, _, _| unreachable!());
    }

    #[test]
    fn unassigned_direct_opening_binds_both_debits_before_the_closed_case_without_supplier_credit() {
        check_direct_deposit(false, |_, _, _, _| {});
    }

    #[test]
    fn released_direct_fees_stay_spent_for_first_exec_and_response_grants_until_detach() {
        use court::accepted::source;
        check_direct_deposit(false, |route, claim, actor, tip| {
            let next = Observed { block: h(81), ..tip };
            let free = charge(90).1;
            spent::check_retired(route, (tip.block, tip.daa), |_| unreachable!()).unwrap();
            check_proposed(route, free, None).unwrap();
            for (tx, point, _, _) in [charge(76), charge(77)] {
                let id = source(point).unwrap();
                let sibling = TransactionOutpoint::new(point.transaction_id, 1);
                check_proposed(route, free, Some(sibling)).unwrap();
                assert!(check_proposed(route, point, None).is_err());
                assert!(check_proposed(route, free, Some(point)).is_err());
                assert!(check_fee_sources(route, |source| source == id).is_err());
                assert!(check_carried(route, &BTreeSet::from([tx]), &BTreeSet::new()).is_err());
                assert!(check_carried(route, &BTreeSet::new(), &BTreeSet::from([id])).is_err());
                let retired = spent::check_retired(route, (next.block, next.daa), |input| {
                    if input == point { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) }
                });
                assert_eq!(retired.unwrap_err().kind(), io::ErrorKind::WouldBlock);
                let pair = [point, free];
                let other = court::MaterialAccount {
                    responses: Some(court::ResponseFunding {
                        original: pair,
                        current: pair,
                        payer: h(22),
                        maximum: 80,
                        remaining: 80,
                        supplier_paid: 0,
                        third_party_paid: 0,
                        held: true,
                    }),
                    ..Default::default()
                };
                let mut edge = Spent::default();
                edge.edge(&other, next, next).unwrap();
                assert!(edge.check_edge(route, next).is_err());
                let mut snapshot = Spent::default();
                snapshot.append_snapshot(route, claim, &Default::default()).unwrap();
                snapshot.append(&other).unwrap();
                assert!(snapshot.seal().is_err());
                // An older, still-indexed leg of this very claim is one
                // reservation over the paid coin, not a second charge.
                let mut own = Spent::default();
                own.append_snapshot(route, claim, &other).unwrap();
                own.seal().unwrap();
                // A fee receipt alone does not select the direct case.
                let case = (TABLE, material_key(claim, actor));
                let raw = route.aux.remove(&case).unwrap();
                assert!(check_proposed(route, free, None).is_err());
                let count = (TABLE, public_key(super::super::super::OPENING_COUNT, claim));
                let value = route.aux.remove(&count).unwrap();
                check_proposed(route, point, None).unwrap();
                edge.check_edge(route, next).unwrap();
                route.aux.insert(count, value);
                route.aux.insert(case, raw);
                assert!(edge.check_edge(route, next).is_err());
            }
        });
    }

    fn check_direct_deposit(late: bool, released_case: impl FnOnce(&mut Route, Hash64, Hash64, Observed)) {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_qf1::{TreeKind, hex64_terminal::hash};
        use crate::palw_state_v2::qf1_terminal_court::{
            CLOCKS, LOCAL_EVIDENCE_CONTRACT, OPENING_BYTES, OPENING_COUNT, WINNER_TRACE_DESCRIPTOR, shared_openings,
        };
        use crate::palw_tb1::{panel_material::PublicOpening, winner_capacity::LocalEvidencePolicy, winner_clock::Deadlines};

        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let claim = h(10);
        let pos = PublicOpening { tree: TreeKind::Trace, index: 0, tile: None };
        let actor = pos.key(claim);
        let d = duty();
        let now = Observed { daa: d.deadline, ..at(8, 99) };
        let descriptor = h(9);
        let attempt = [3u8; 32];
        let leaf = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[4], &0u64.to_le_bytes(), &[5]]);
        let root = hash(
            b"MISAKA/PALW/TIR/hex64-work/root/v1",
            &[&descriptor.as_bytes(), &attempt, &[4], &1u64.to_le_bytes(), &leaf.as_bytes()],
        );
        let case =
            PanelMaterialCase { request: d.request.block, deadline: d.deadline, attempt, root, count: 1, index: 0, pending: true };
        let policy = LocalEvidencePolicy {
            from_daa: 0,
            concurrent_cases: 1,
            openings_per_case: 4,
            parameter_pieces_per_case: 2,
            parallel_openings: 2,
        };
        let clock = Deadlines {
            accepted: 1,
            notice_until: 95,
            hard_until: 100,
            material_until: 101,
            liability_until: 102,
            evidence_bytes: 65536,
            source_body_bytes: 1,
            max_position_tiles: 2,
        };
        let record = [public_key(shared_openings::RECORD, claim).as_slice(), &[4], &[0; 12]].concat();
        let owner = [REQUEST_SUPPLIER.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat();
        let pay = public_key(MATERIAL_PAYMENT, now.block);
        let paid =
            |(transaction, input, payer, fee): Debit| borsh::to_vec(&MaterialPayment { transaction, input, payer, fee }).unwrap();
        let deposit = paid(charge(76));
        let bytes = vec![0, 1, 5];
        for (k, v) in [
            (key(CLAIM, claim), Vec::new()),
            (public_key(CLOCKS, claim), borsh::to_vec(&clock).unwrap()),
            (public_key(OPENING_BYTES, claim), borsh::to_vec(&3u64).unwrap()),
            (public_key(OPENING_COUNT, claim), borsh::to_vec(&1u64).unwrap()),
            (public_key(LOCAL_EVIDENCE_CONTRACT, claim), borsh::to_vec(&(policy, h(11))).unwrap()),
            (public_key(WINNER_TRACE_DESCRIPTOR, claim), borsh::to_vec(&descriptor).unwrap()),
            (index(claim, actor), borsh::to_vec(&d).unwrap()),
            (owner.clone(), borsh::to_vec(&d.owner).unwrap()),
            (material_key(claim, actor), borsh::to_vec(&case).unwrap()),
            (pay.clone(), deposit.clone()),
            (record.clone(), bytes.clone()),
        ] {
            route.aux.insert((TABLE, k), v);
        }
        let add = |key, value| Entry::KernelRouteRow { table: TABLE, key, old: None, new: Some(value) };
        let remove = Entry::KernelRouteRow { table: TABLE, key: opening_part_key(claim, actor), old: Some(Vec::new()), new: None };
        let rows = [add(pay.clone(), deposit.clone()), remove, add(record.clone(), bytes.clone())];
        let check = |route: &Route, rows: &[Entry], at| {
            let mut spent = Spent::default();
            check_material_changes(route, rows, at, &mut spent)?;
            spent.check_edge(route, at)
        };
        let registered = |payment: Debit| (TABLE, key(SOURCE, court::accepted::source(payment.1).unwrap()));
        if !late {
            route.aux.remove(&(TABLE, owner));
            route.aux.remove(&(TABLE, index(claim, actor)));
            let closed = PanelMaterialCase { request: now.block, deadline: clock.hard_until + 1, pending: false, ..case };
            let case_key = material_key(claim, actor);
            let raw = borsh::to_vec(&closed).unwrap();
            let reference = public_key(REFERENCE_PAYMENT, now.block);
            route.aux.insert((TABLE, case_key.clone()), raw.clone());
            route.aux.insert((TABLE, reference.clone()), paid(charge(77)));
            let direct = [add(reference, paid(charge(77))), rows[0].clone(), rows[2].clone(), add(case_key.clone(), raw)];
            check(&route, &direct, now).unwrap();
            // A legitimate bulk release removes the physical record and
            // byte counter, while the direct case still points at both debits.
            let released = route.aux.remove(&(TABLE, record.clone())).unwrap();
            let stock = (TABLE, public_key(OPENING_BYTES, claim));
            let counter = route.aux.remove(&stock).unwrap();
            let mut visited = 0;
            direct::visit(&route, claim, |case, opening, paid, reference| {
                assert_eq!((case.request, opening.key(claim)), (now.block, actor));
                assert_eq!(debit(paid)?, charge(76));
                assert_eq!(reference.map(debit).transpose()?, Some(charge(77)));
                visited += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(visited, 1);
            released_case(&mut route, claim, actor, now);
            let prior = (TABLE, [REQUEST_AT.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat());
            route.aux.insert(prior.clone(), borsh::to_vec(&(now.block, now.daa)).unwrap());
            direct::visit(&route, claim, |_, _, _, _| panic!("ordinary request is not an initial direct deposit")).unwrap();
            route.aux.remove(&prior);
            let receipt = (TABLE, pay.clone());
            route.aux.remove(&receipt);
            assert!(direct::visit(&route, claim, |_, _, _, _| Ok(())).is_err());
            route.aux.insert(receipt, deposit.clone());
            route.aux.insert(stock, counter);
            route.aux.insert((TABLE, record.clone()), released);
            assert!(check(&route, &direct[1..], now).is_err());
            assert!(check(&route, &direct[..3], now).is_err());
            for (a, b) in [(1, 2), (2, 3)] {
                let mut reversed = direct.clone();
                reversed.swap(a, b);
                assert!(check(&route, &reversed, now).is_err());
            }
            for payment in [charge(76), charge(77)] {
                route.aux.insert(registered(payment), borsh::to_vec(&h(81)).unwrap());
                assert!(check(&route, &direct, now).is_err());
                route.aux.remove(&registered(payment));
            }
            let input = (TABLE, crate::palw_state_v2::qf1_terminal_court::supplier_input_key(charge(77).1));
            route.aux.insert((TABLE, key(RESPONSE, h(82))), Vec::new());
            route.aux.insert(input.clone(), borsh::to_vec(&h(82)).unwrap());
            assert!(check(&route, &direct, now).is_err());
            route.aux.remove(&input);
            check(&route, &direct, now).unwrap();
            for other in [
                PanelMaterialCase { pending: true, ..closed.clone() },
                PanelMaterialCase { request: h(23), ..closed.clone() },
                PanelMaterialCase { deadline: clock.hard_until, ..closed.clone() },
            ] {
                let raw = borsh::to_vec(&other).unwrap();
                route.aux.insert((TABLE, case_key.clone()), raw.clone());
                let mut changed = direct.clone();
                changed[3] = add(case_key.clone(), raw);
                assert!(check(&route, &changed, now).is_err());
            }
            assert!(!route.aux.contains_key(&(TABLE, index(claim, actor))));
            return;
        }
        let prior = (TABLE, [REQUEST_AT.as_slice(), claim.as_byte_slice(), actor.as_byte_slice()].concat());
        route.aux.insert(prior, borsh::to_vec(&(d.request.block, d.request.daa)).unwrap());
        check(&route, &rows, now).unwrap();
        // The case still names the earlier request and its distinct
        // payment. Reopen the replacement only on the actual deposit edge.
        let interested = |c, a| (c, a) == (claim, actor);
        let reopened = direct::replacement(&route, &rows, now.block, interested).unwrap();
        assert_eq!(reopened, Some((claim, actor, bytes.as_slice())));
        assert!(direct::replacement(&route, &rows, d.request.block, interested).is_err());
        assert!(direct::replacement(&route, &rows[1..], now.block, interested).is_err());
        assert!(direct::replacement(&route, &[rows[0].clone(), rows[2].clone()], now.block, interested).is_err());
        assert!(direct::replacement(&route, &rows, now.block, |_, _| false).unwrap().is_none());
        route.aux.insert(registered(charge(76)), borsh::to_vec(&h(81)).unwrap());
        assert!(check(&route, &rows, now).is_err());
        route.aux.remove(&registered(charge(76)));
        assert!(check(&route, &rows, Observed { daa: now.daa - 1, ..now }).is_err());
        assert!(check(&route, &rows, Observed { daa: clock.hard_until + 1, ..now }).is_err());
        assert!(check(&route, &rows[1..], now).is_err());
        assert!(check(&route, &[rows[0].clone(), rows[2].clone()], now).is_err());
        let mut locked = d;
        locked.inconclusive = Some(now);
        route.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&locked).unwrap());
        assert!(check(&route, &rows, now).is_err());
        route.aux.insert((TABLE, index(claim, actor)), borsh::to_vec(&d).unwrap());
        let mut reversed = rows.clone();
        reversed.swap(1, 2);
        assert!(check(&route, &reversed, now).is_err());
        // A different record of exactly the same size is not the requested leaf.
        route.aux.insert((TABLE, record.clone()), vec![0, 1, 6]);
        let mut wrong = rows.clone();
        wrong[2] = add(record.clone(), vec![0, 1, 6]);
        assert!(check(&route, &wrong, now).is_err());
        route.aux.insert((TABLE, record), bytes);
        // The original request already spent this input.
        route.aux.insert((TABLE, pay.clone()), paid(d.paid.0));
        let mut reused = rows.clone();
        reused[0] = add(pay.clone(), paid(d.paid.0));
        assert!(check(&route, &reused, now).is_err());
        route.aux.insert((TABLE, pay), deposit);
        check(&route, &rows, now).unwrap();
        assert_eq!(get::<Duty>(&route, index(claim, actor)).unwrap(), Some(d));
        assert!(!route.aux.contains_key(&(TABLE, public_key(OPENING_REPLY, actor))));
    }

    #[test]
    fn a_resumed_supply_answer_closes_only_the_original_paid_coordinate() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        use crate::palw_qf1::TreeKind;
        use crate::palw_tb1::panel_material::PublicOpening;
        let mut route = Route::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default());
        let claim = h(10);
        let actor = PublicOpening { tree: TreeKind::Trace, index: 3, tile: None }.key(claim);
        let request = duty();
        let initial = PanelMaterialCase {
            request: request.request.block,
            deadline: request.deadline,
            attempt: [9; 32],
            root: h(42),
            count: 9,
            index: 3,
            pending: true,
        };
        let scoped = |tag: &[u8]| [tag, claim.as_byte_slice(), actor.as_byte_slice()].concat();
        let put = |route: &mut Route, key: Vec<u8>, value| {
            let old = route.aux.insert((TABLE, key.clone()), value);
            Entry::KernelRouteRow { table: TABLE, new: route.aux.get(&(TABLE, key.clone())).cloned(), key, old }
        };
        let slot = opening_part_key(claim, actor);
        let start = [
            put(&mut route, slot.clone(), Vec::new()),
            put(&mut route, scoped(REQUEST_SUPPLIER), borsh::to_vec(&request.owner).unwrap()),
            put(&mut route, scoped(REQUEST_AT), borsh::to_vec(&(request.request.block, request.request.daa)).unwrap()),
            put(&mut route, material_key(claim, actor), borsh::to_vec(&initial).unwrap()),
        ];
        let open = |rows: &[Entry], i| payments::check_coordinate(&route, rows, i, claim, actor, None, request);
        open(&start, start.len()).unwrap();
        assert!(open(&start[1..], 3).is_err());
        assert!(open(&[start[0].clone(), start[1].clone(), start[3].clone()], 3).is_err());
        assert!(open(&start, 3).is_err());
        let mut reused = start.clone();
        let Entry::KernelRouteRow { old, .. } = &mut reused[0] else { unreachable!() };
        *old = Some(Vec::new());
        assert!(open(&reused, reused.len()).is_err());
        let turn = put(&mut route, scoped(REQUEST_TURN), borsh::to_vec(&(50u64, 60u64)).unwrap());
        assert!(payments::check_coordinate(&route, &start, start.len(), claim, actor, None, request).is_err());
        let scheduled = [start[0].clone(), turn, start[1].clone(), start[2].clone(), start[3].clone()];
        payments::check_coordinate(&route, &scheduled, scheduled.len(), claim, actor, None, request).unwrap();
        let mut resumed: Duty = borsh::from_slice(&borsh::to_vec(&request).unwrap()).unwrap();
        let reply = at(13, 99);
        resumed.advance(reply, Some((reply, (charge(55), None))), 100).unwrap();
        let answered = PanelMaterialCase { pending: false, ..initial.clone() };
        let finish = [
            Entry::KernelRouteRow { table: TABLE, old: route.aux.remove(&(TABLE, slot.clone())), key: slot, new: None },
            put(&mut route, public_key(OPENING_REPLY, actor), borsh::to_vec(&reply.block).unwrap()),
            put(&mut route, material_key(claim, actor), borsh::to_vec(&answered).unwrap()),
        ];
        let close = |rows: &[Entry]| payments::check_coordinate(&route, rows, rows.len(), claim, actor, Some(request), resumed);
        close(&finish).unwrap();
        assert!(close(&finish[..2]).is_err());
        assert!(close(&finish[1..]).is_err());
        let mut replaced = finish.clone();
        let Entry::KernelRouteRow { old, .. } = &mut replaced[0] else { unreachable!() };
        *old = Some(vec![1]);
        assert!(close(&replaced).is_err());
        assert!(close(&[start[1].clone(), finish[0].clone(), finish[1].clone(), finish[2].clone()]).is_err());
        for changed in [
            PanelMaterialCase { root: h(52), ..initial.clone() },
            PanelMaterialCase { pending: false, ..initial.clone() },
            PanelMaterialCase { deadline: initial.deadline + 1, ..initial.clone() },
        ] {
            let mut wrong = finish.clone();
            let Entry::KernelRouteRow { old, .. } = &mut wrong[2] else { unreachable!() };
            *old = Some(borsh::to_vec(&changed).unwrap());
            assert!(close(&wrong).is_err());
        }
        close(&finish).unwrap();
        let retry = (TABLE, scoped(crate::palw_state_v2::qf1_terminal_court::REQUEST_RETRY));
        route.aux.insert(retry.clone(), borsh::to_vec(&52u64).unwrap());
        assert!(payments::check_coordinate(&route, &finish, finish.len(), claim, actor, Some(request), resumed).is_err());
        route.aux.remove(&retry);
        payments::check_coordinate(&route, &finish, finish.len(), claim, actor, Some(request), resumed).unwrap();
    }

    #[test]
    fn accepted_at_lock_precedes_sweep_and_reorg_keeps_the_first_unproven_position() {
        let mut answered = duty();
        let reply = Some((at(5, 100), (charge(53), None)));
        answered.advance(at(5, 100), reply, 100).unwrap();
        assert_eq!(answered.inconclusive, None);
        let mut cold: Duty = borsh::from_slice(&borsh::to_vec(&answered).unwrap()).unwrap();
        cold.advance(at(6, 130), reply, 100).unwrap();
        assert_eq!(cold, answered);
        assert!(cold.advance(at(7, 140), None, 100).is_err());
        let mut sibling = duty();
        sibling.advance(at(8, 99), None, 100).unwrap();
        assert!(sibling.inconclusive.is_none());
        assert!(sibling.advance(at(9, 100), reply, 100).is_err());
        sibling.advance(at(10, 250), None, 100).unwrap();
        let terminal = sibling;
        sibling.advance(at(11, 251), None, 100).unwrap();
        assert_eq!(sibling.inconclusive, Some(at(10, 250)));
        assert!(sibling.advance(at(12, 252), Some((at(12, 252), (charge(55), None))), 100).is_err());
        assert_eq!(sibling, terminal);
        assert_eq!(sibling.paid, answered.paid);
    }
    #[test]
    fn supplier_batch_charges_each_accepted_transaction_once_without_erasing_other_coordinates() {
        let mut history = Account::default();
        let mut first = duty();
        let mut second = first;
        first.advance(at(9, 97), Some((at(9, 97), (charge(53), None))), 100).unwrap();
        history.record(h(10), first).unwrap();
        history.record(h(11), second).unwrap();
        assert_eq!(history.receipts.paid().unwrap(), 90);
        assert!(history.receipts.pending());
        let mut replay = Account::default();
        second.advance(at(12, 100), None, 100).unwrap();
        replay.record(h(10), first).unwrap();
        replay.record(h(11), second).unwrap();
        assert_eq!(history.receipts.charges, replay.receipts.charges);
        assert!(!replay.receipts.pending());
        assert_eq!(replay.receipts.duties[&h(11)].inconclusive, Some(at(12, 100)));
        assert_eq!(replay.receipts.duties[&h(10)].reply, Some(at(9, 97)));
        let mut damaged = duty();
        damaged.paid.0.3 += 1;
        assert!(replay.record(h(13), damaged).is_err());
        let mut conflicting = duty();
        conflicting.paid.0.0 = h(999);
        assert!(history.record(h(14), conflicting).is_err());
    }

    #[test]
    fn inconclusive_never_releases_an_unrelated_or_unreadable_supplier_obligation() {
        let mut account = Account::default();
        let mut first = duty();
        first.advance(at(6, 100), None, 100).unwrap();
        account.record(h(7), first).unwrap();
        let only = BTreeSet::from([h(7)]);
        let both = BTreeSet::from([h(7), h(8)]);
        assert!(!still_pending(&account.receipts, &only, Some(1)).unwrap());
        assert!(still_pending(&account.receipts, &only, Some(0)).is_err());
        assert!(still_pending(&account.receipts, &BTreeSet::new(), Some(0)).is_err());
        assert!(still_pending(&account.receipts, &both, Some(2)).unwrap());
        account.record(h(8), duty()).unwrap();
        assert!(still_pending(&account.receipts, &both, Some(2)).unwrap());
    }

    #[test]
    fn material_fees_must_precede_the_same_duty_and_only_a_grouped_request_shares_them() {
        use payments::NativeFees;
        let d = duty();
        let write = |at: Observed, tag: &[u8], (transaction, input, payer, fee): Debit| Entry::KernelRouteRow {
            table: TABLE,
            key: public_key(tag, at.block),
            old: None,
            new: Some(borsh::to_vec(&MaterialPayment { transaction, input, payer, fee }).unwrap()),
        };
        let main = || write(d.request, MATERIAL_PAYMENT, d.paid.0);
        let reference = || write(d.request, REFERENCE_PAYMENT, d.paid.1.unwrap());
        let receipts = [reference(), main()];
        let bind = |cache: &mut Option<NativeFees>, rows: &[Entry], i, claim| {
            NativeFees::bind(cache, rows, i, d.request, claim, None, d)
        };
        let mut cache = None;
        bind(&mut cache, &receipts, 2, h(1)).unwrap();
        bind(&mut cache, &receipts, 3, h(1)).unwrap();
        assert!(bind(&mut cache, &receipts, 4, h(2)).is_err());
        assert!(bind(&mut None, &receipts, 1, h(1)).is_err());
        assert!(bind(&mut None, &[main()], 1, h(1)).is_err());
        assert!(bind(&mut None, &[main(), reference(), main()], 3, h(1)).is_err());
        assert!(bind(&mut None, &[write(at(90, 90), MATERIAL_PAYMENT, d.paid.0), reference()], 2, h(1)).is_err());
        let mut replaced = main();
        if let Entry::KernelRouteRow { old, .. } = &mut replaced {
            *old = Some(vec![]);
        }
        assert!(bind(&mut None, &[replaced, reference()], 2, h(1)).is_err());

        let mut answered = d;
        let now = at(9, 98);
        let payment = charge(53);
        answered.advance(now, Some((now, (payment, None))), 100).unwrap();
        let reply = [write(now, MATERIAL_PAYMENT, payment)];
        let mut cache = None;
        NativeFees::bind(&mut cache, &reply, 1, now, h(1), Some(d), answered).unwrap();
        assert!(NativeFees::bind(&mut cache, &reply, 2, now, h(1), Some(d), answered).is_err());
        let mut locked = d;
        let lock = at(12, 100);
        locked.advance(lock, None, 100).unwrap();
        NativeFees::bind(&mut None, &[], 0, lock, h(1), Some(d), locked).unwrap();
    }

    #[test]
    fn supplier_history_has_a_separate_exact_native_shape() {
        let mut item = duty();
        item.advance(at(10, 100), None, 100).unwrap();
        let bytes = borsh::to_vec(&item).unwrap();
        let k = index(h(10), h(11));
        assert!(is_row(&k));
        assert!(!is_row(&k[..136]));
        let mut reader = NativeWireReaderV1::new(bytes.as_slice(), bytes.len() as u64);
        scan(&mut reader).unwrap();
        assert_eq!(reader.remaining(), 0);
        let n = bytes.len() - 1;
        assert!(scan(&mut NativeWireReaderV1::new(&bytes[..n], n as u64)).is_err());
    }
}
