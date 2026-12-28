//! Mirrors the private holder journal encoding in funding/autonomy_policy/group.
//! Legacy records are single Borsh structs. Groups add a policy, checksum,
//! zero source count, tag and member count. There is no new serialization.
use super::*;
use borsh::BorshDeserialize;

const MAX_RECORD: usize = 16 << 10;
const HEADER: usize = 141;
const ONE: usize = 3 * 64 + 4 + 68 + 1 + 5 * 8;
const ORDINARY: usize = (MAX_RECORD - HEADER) / ONE;
#[derive(Clone, Copy, PartialEq, Eq, BorshDeserialize)]
#[cfg_attr(test, derive(borsh::BorshSerialize))]
pub(super) enum Source {
    Spendable,
    Gc2,
    Supplier,
    Income,
    Original,
    Tb1,
}
#[derive(BorshDeserialize)]
#[cfg_attr(test, derive(borsh::BorshSerialize))]
pub(super) struct Row {
    pub action: Hash64,
    pub binding: Hash64,
    pub sources: Vec<Point>,
    pub class: Source,
    pub fee: u64,
    pub amount: u64,
    pub bytes: u64,
    tip: Hash64,
    epoch: u64,
    pub daa: u64,
}
impl Row {
    fn charge(&self) -> (&[Point], Source, u64, u64, u64) {
        (&self.sources, self.class, self.fee, self.amount, self.bytes)
    }
    fn ordinary(&self) -> bool {
        matches!(self.class, Source::Spendable | Source::Income)
    }
}

pub(super) fn decode(id: Hash64, index: usize, raw: &[u8]) -> io::Result<(Vec<Row>, Option<Row>)> {
    let count = u32::from_le_bytes(raw.get(128..132).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    if count != 0 {
        if count > 64 || raw.len() != ONE + 68 * (count - 1) {
            return Err(bad());
        }
        return Ok((vec![borsh::from_slice(raw)?], None));
    }
    let n = *raw.get(140).ok_or_else(bad)? as usize;
    let checksum = digest(&[id.as_byte_slice().as_slice(), &(index as u64).to_le_bytes(), &raw[128..]].concat());
    if !(2..=ORDINARY.max(32)).contains(&n)
        || raw.len() != HEADER + n * ONE
        || &raw[..64] != id.as_byte_slice()
        || &raw[64..128] != checksum.as_byte_slice()
    {
        return Err(bad());
    }
    let mut rows = Vec::<Row>::with_capacity(n);
    for part in raw[HEADER..].chunks_exact(ONE) {
        if part[128..132] != 1u32.to_le_bytes() {
            return Err(bad());
        }
        rows.push(borsh::from_slice(part)?);
    }
    let tag = &raw[132..140];
    if tag == b"TB1FEE04" {
        if n != 2 {
            return Err(bad());
        }
        let hold = rows.pop();
        return Ok((rows, hold));
    }
    let (expected, limit) = if rows[0].class == Source::Spendable && rows[1..].iter().all(|r| r.class == Source::Tb1) {
        (b"TB1FEE02", 32)
    } else if n > 4 && rows.iter().all(Row::ordinary) {
        (b"TB1FEE03", ORDINARY)
    } else {
        (b"TB1FEE01", 4)
    };
    if tag != expected || n > limit {
        return Err(bad());
    }
    Ok((rows, None))
}

#[derive(Default)]
struct Budget {
    actions: usize,
    fees: u64,
    input: u64,
    bytes: u64,
    future: HashMap<Hash64, Row>,
}
impl Budget {
    fn book(&mut self, t: &Operation, r: &Row) -> io::Result<()> {
        if r.action == Hash64::default()
            || r.binding == Hash64::default()
            || r.fee == 0
            || r.fee > t.maximum_fee_per_action_sompi
            || r.amount <= r.fee
            || r.bytes == 0
            || !(t.not_before_daa..t.expires_daa).contains(&r.daa)
        {
            return Err(bad());
        }
        if let Some(previous) = self.future.remove(&r.action) {
            if previous.charge() != r.charge() {
                return Err(bad());
            }
            return Ok(());
        }
        self.actions += 1;
        if self.actions > t.maximum_actions as usize {
            return Err(bad());
        }
        charge(&mut self.fees, r.fee, t.maximum_total_fees_sompi)?;
        charge(&mut self.input, r.amount, t.maximum_reserved_input_sompi)?;
        charge(&mut self.bytes, r.bytes, t.maximum_signed_bytes)
    }
}

pub(super) fn groups(
    root: &Path,
    t: &Operation,
    key: &Key,
    id: Hash64,
    slots: Slots,
    evidence: &mut evidence::Evidence,
) -> io::Result<Vec<RequiredHold>> {
    let used = !slots.files.is_empty();
    let child = authority::Child::open(root, key, id, t, used)?;
    let pool = authority::Pool::open(root, key, id, t, used)?;
    // A pre-approval source pin has no final payer binding, so it cannot
    // be imported as an ordinary debit or silently released. Fail before
    // enrollment activation while the original standalone holder can finish.
    let pins = Slots::new(root, child.as_ref().map(|_| (id, t.maximum_actions)), "tb1-source-v1-", "")?;
    let held = Slots::new(root, child.as_ref().map(|_| (id, t.maximum_actions)), "resident-source-held-v1-", "")?;
    if held.files.keys().any(|i| !pins.files.contains_key(i)) || pins.files.keys().any(|i| !slots.files.contains_key(i)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unfinished TB1 source pin without a corresponding payment reservation",
        ));
    }
    let mut budget = Budget::default();
    let mut groups = Vec::new();
    let mut funds = evidence::Funds::open(root, t, id)?;
    slots.walk(root, MAX_RECORD, |index, raw, record| {
        let (rows, hold) = decode(id, index, raw)?;
        if child.is_some() && rows.len() != 1 {
            return Err(bad());
        }
        if let Some(q) = hold {
            let join = &rows[0];
            if pool.pairs.get(&join.action) != Some(&q.action)
                || q.class != Source::Spendable
                || q.sources.len() != 1
                || pool.keys.get(&q.action) != q.sources.first()
                || !join.ordinary()
                || join.binding == digest(&[])
                || q.binding != digest(&[])
                || (q.tip, q.epoch, q.daa) != (join.tip, join.epoch, join.daa)
                || evidence.contains(q.action)
                || budget.future.contains_key(&q.action)
            {
                return Err(bad());
            }
            // This quote consumes budget but is not a debit or a physical slot.
            budget.book(t, &q)?;
            budget.future.insert(q.action, q);
        }
        let mut inputs = Vec::new();
        for r in &rows {
            if let Some(scope) = &child {
                scope.check(root, index, r)?;
            }
            if let Some(expected) = pool.keys.get(&r.action) {
                if r.class != Source::Spendable || r.sources.as_slice() != [*expected] || r.binding == digest(&[]) {
                    return Err(bad());
                }
            } else if r.sources.iter().any(|p| pool.protected.contains(p)) {
                return Err(bad());
            }
            budget.book(t, r)?;
            let depth = funds.check(r)?;
            let tx = evidence.ordinary(root, key, r)?;
            funds.origin(r, depth, tx.as_ref())?;
            inputs.extend(r.sources.iter().map(|p| (*p, r.action, r.binding)));
        }
        let mut grant = resident_hold(t.genesis, id, index, record, &inputs)?;
        if let Some(raw) = read(root, &format!("resident-source-held-v1-{id}-{index}"), 256)? {
            use misaka_input_reservations::shared::Membership;
            let [row] = rows.as_slice() else { return Err(bad()) };
            let [input] = row.sources.as_slice() else { return Err(bad()) };
            let pin = (row.action, *input, row.amount);
            if child.is_none() || borsh::to_vec(&pin)? != raw || read(root, &format!("resident-shared-inputs-v1-{id}"), 64)?.is_none()
            {
                return Err(bad());
            }
            groups.push(Membership::source_hold(t.genesis, id, index, pin)?);
            Membership::after_source(&mut grant, t.genesis, *input)?;
        }
        groups.push(grant);
        Ok(rows.len())
    })?;
    funds.finish(evidence)?;
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn charged_key_budget_changes_neither_the_physical_slot_nor_the_total() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        super::super::tests::fixture(temp.path())?;
        let signed: legacy::SignedAutonomousOperationPolicyV1 =
            serde_json::from_slice(&required(temp.path(), OPERATION, POLICY_BYTES)?)?;
        let mut terms = signed.terms;
        terms.maximum_actions = 1;
        let h = Hash64::from_u64_word;
        let row = |binding, fee| Row {
            action: h(10),
            binding,
            sources: vec![terms.authorized_sources[0]],
            class: Source::Spendable,
            fee,
            amount: 20,
            bytes: 100,
            tip: h(2),
            epoch: 2,
            daa: 20,
        };
        let pending = || -> io::Result<Budget> {
            let mut budget = Budget::default();
            let quote = row(digest(&[]), 1);
            budget.book(&terms, &quote)?;
            budget.future.insert(quote.action, quote);
            Ok(budget)
        };
        let mut exact = pending()?;
        exact.book(&terms, &row(h(9), 1))?;
        assert_eq!((exact.actions, exact.input, exact.fees, exact.bytes), (1, 20, 1, 100));
        assert!(exact.future.is_empty());
        assert!(pending()?.book(&terms, &row(h(9), 2)).is_err());
        Ok(())
    }
}
