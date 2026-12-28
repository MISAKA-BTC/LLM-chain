//! Historical files are evidence of a debit, never of current spendability.
//! No submission, signing, repair or chain-state decision on this path.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::{p2pkh_mldsa87_payload, p2pkh_mldsa87_spk},
    palw_autonomous_income::NativeServiceIncomeV1,
    palw_minimal_review_v1::fees::{MinimalReviewFeeInstructionV1, TAG},
    tx::{Transaction, UtxoEntry},
};
use ordinary::{Row, Source};

const MAX_SIGNED: usize = 16 << 20;

#[derive(borsh::BorshDeserialize)]
struct Change {
    point: Point,
    amount: u64,
    parent: Hash64,
    binding: Hash64,
    depth: u32,
}

#[derive(Default)]
pub(super) struct Funds {
    initial: HashSet<Point>,
    income: HashMap<Point, u64>,
    change: HashMap<Point, Change>,
    verified: HashSet<Point>,
}

impl Funds {
    pub(super) fn open(root: &Path, t: &Operation, id: Hash64) -> io::Result<Self> {
        let mut funds = Self { initial: t.authorized_sources.iter().copied().collect(), ..Self::default() };
        if let Some(cap) = t.service_income {
            let mut total = 0;
            receipts(root, "income", id, cap.maximum_outputs, 64 << 10, |raw| {
                let proof: NativeServiceIncomeV1 = borsh::from_slice(raw)?;
                proof.check_bundle()?;
                if proof.genesis != t.genesis
                    || proof.recipient != t.payer
                    || proof.events.iter().any(|event| Some(event.protocol_profile) != t.gc2_profile)
                    || funds.initial.contains(&proof.outpoint)
                    || funds.income.insert(proof.outpoint, proof.sompi).is_some()
                {
                    return Err(bad());
                }
                charge(&mut total, proof.sompi, cap.maximum_sompi)
            })?;
        }
        if let Some(cap) = t.confirmed_change {
            let mut total = 0;
            receipts(root, "change", id, cap.maximum_outputs, 1024, |raw| {
                let c: Change = borsh::from_slice(raw)?;
                if c.point.index != 0
                    || c.depth == 0
                    || c.depth > cap.maximum_depth
                    || c.amount == 0
                    || funds.initial.contains(&c.point)
                    || funds.income.contains_key(&c.point)
                {
                    return Err(bad());
                }
                charge(&mut total, c.amount, cap.maximum_total_sompi)?;
                if funds.change.insert(c.point, c).is_some() {
                    return Err(bad());
                }
                Ok(())
            })?;
        }
        Ok(funds)
    }

    pub(super) fn check(&self, r: &Row) -> io::Result<u32> {
        if r.class == Source::Income {
            if r.sources.len() != 1 || self.income.get(&r.sources[0]) != Some(&r.amount) {
                return Err(bad());
            }
            return Ok(0);
        }
        let mut depth = 0;
        let mut initial = false;
        let mut known = 0;
        for point in &r.sources {
            if self.initial.contains(point) {
                initial = true;
                continue;
            }
            let c = self.change.get(point).filter(|_| self.verified.contains(point)).ok_or_else(bad)?;
            depth = depth.max(c.depth);
            charge(&mut known, c.amount, r.amount)?;
        }
        if (!initial && known != r.amount) || (initial && known >= r.amount) {
            return Err(bad());
        }
        Ok(depth)
    }

    pub(super) fn origin(&mut self, r: &Row, depth: u32, tx: Option<&Transaction>) -> io::Result<()> {
        let Some(tx) = tx else { return Ok(()) };
        let point = Point::new(tx.id(), 0);
        let Some(c) = self.change.get(&point) else { return Ok(()) };
        if c.parent != r.action
            || c.binding != r.binding
            || c.depth != depth.checked_add(1).ok_or_else(bad)?
            || c.amount != r.amount.checked_sub(r.fee).ok_or_else(bad)?
            || tx.outputs.len() != 1
            || !self.verified.insert(point)
        {
            return Err(bad());
        }
        Ok(())
    }
    pub(super) fn finish(self, evidence: &mut Evidence) -> io::Result<()> {
        if self.verified.len() != self.change.len() {
            return Err(bad());
        }
        evidence.owned.extend(self.initial);
        evidence.owned.extend(self.income.into_keys());
        evidence.owned.extend(self.verified);
        Ok(())
    }
}

fn receipts(
    root: &Path,
    kind: &str,
    id: Hash64,
    max: u32,
    size: usize,
    mut consume: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    // Other policies may retain independent projections in the same directory.
    let prefix = format!("autonomous-{kind}-{id}-");
    let mut slots = HashSet::new();
    for file in fs::read_dir(root)? {
        let name = file?.file_name();
        let Some(tail) = name.as_encoded_bytes().strip_prefix(prefix.as_bytes()) else { continue };
        let i = std::str::from_utf8(tail).ok().and_then(|s| s.parse::<u32>().ok()).ok_or_else(bad)?;
        if i >= max || i.to_string().as_bytes() != tail || !slots.insert(i) {
            return Err(bad());
        }
    }
    for i in 0..slots.len() {
        if !slots.contains(&(i as u32)) {
            return Err(bad());
        }
        consume(&required(root, &format!("{prefix}{i}"), size)?)?;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Evidence {
    ready: Option<ready::Plan>,
    ready_files: HashSet<String>,
    actions: HashSet<Hash64>,
    inputs: HashSet<Point>,
    owned: HashSet<Point>,
}
impl Evidence {
    pub(super) fn new(ready: Option<ready::Plan>) -> Self {
        Self { ready, ..Self::default() }
    }
    pub(super) fn contains(&self, action: Hash64) -> bool {
        self.actions.contains(&action)
    }
    fn insert(&mut self, action: Hash64, points: &[Point]) -> io::Result<()> {
        if !self.actions.insert(action) || points.iter().any(|&p| !self.inputs.insert(p)) {
            return Err(bad());
        }
        Ok(())
    }
    pub(super) fn ordinary(&mut self, root: &Path, key: &Key, r: &Row) -> io::Result<Option<Transaction>> {
        self.insert(r.action, &r.sources)?;
        let tx = if let Some(plan) = &self.ready {
            let [point] = r.sources.as_slice() else { return Err(bad()) };
            plan.check(r, *point)?;
            let base = format!("ready-fee-{}-{}", point.transaction_id, point.index);
            let lock = format!("{base}.intent");
            let wire = format!("{base}.borsh");
            let Some(tx) = original(root, r.action, r.binding, Some(&wire))? else { return Ok(None) };
            check_pin(root, &lock, r.binding.as_byte_slice(), true)?;
            check_pin(root, &wire, &borsh::to_vec(&tx)?, false)?;
            self.ready_files.extend([lock, wire]);
            tx
        } else if r.class == Source::Tb1 {
            let action = r.action;
            let (binding, legacy) = if let Some(pair) = read(root, &format!("resident-consistency-v1-{action}"), 192)? {
                let (id, scope, binding): (Hash64, Hash64, Hash64) = borsh::from_slice(&pair)?;
                if (id, scope) != (action, r.binding) || binding == Hash64::default() {
                    return Err(bad());
                }
                (binding, false)
            } else if let Some(raw) = read(root, &format!("funded-action-{action}.intent"), 64)? {
                let binding = Hash64::from_bytes(raw.try_into().map_err(|_| bad())?);
                (binding, binding != r.binding)
            } else {
                (r.binding, false)
            };
            let Some(tx) = original(root, action, binding, None)? else { return Ok(None) };
            if binding != r.binding {
                use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::fees::consistency::PACKET_BYTES;
                let [point] = r.sources.as_slice() else { return Err(bad()) };
                if tx.payload.len() != PACKET_BYTES || (legacy && read(root, &format!("funded-action-{action}.guard"), 512)?.is_some())
                {
                    return Err(bad());
                }
                let lock = format!("common-fee-{}-{}", point.transaction_id, point.index);
                check_pin(root, &lock, digest(&tx.payload).as_byte_slice(), true)?;
                check_pin(root, &format!("{lock}.borsh"), &borsh::to_vec(&tx)?, legacy)?;
            }
            tx
        } else {
            let Some(tx) = original(root, r.action, r.binding, None)? else { return Ok(None) };
            tx
        };
        check_transaction(&tx, key, &r.sources, r.amount, r.fee, r.bytes)?;
        if tx.outputs.len() != 1 || tx.payload.starts_with(TAG) {
            return Err(bad());
        }
        Ok(Some(tx))
    }
    pub(super) fn review(&mut self, root: &Path, key: &Key, r: &Review) -> io::Result<()> {
        self.insert(r.action, &[r.input])?;
        let name = format!("minimal-review-payment-{}.borsh", r.action);
        let Some(tx) = original(root, r.action, r.binding, Some(&name))? else { return Ok(()) };
        check_transaction(&tx, key, &[r.input], r.input_sompi, r.fee_sompi, r.signed_bytes)?;
        let payload = MinimalReviewFeeInstructionV1::decode(&tx.payload)?;
        if payload.offer != r.offer
            || payload.allocation != r.allocation
            || tx.outputs.len() != 2
            || tx.outputs[0].value != r.service_sompi
            || p2pkh_mldsa87_payload(&tx.outputs[0].script_public_key).is_none()
        {
            return Err(bad());
        }
        Ok(())
    }

    // A restored directory can be missing both the last append and its
    // receipt. Discover surviving evidence independently of the slots.
    pub(super) fn finish(self, root: &Path) -> io::Result<()> {
        let mut checked = HashSet::new();
        for item in fs::read_dir(root)? {
            let name = item?.file_name();
            let bytes = name.as_encoded_bytes();
            if bytes.starts_with(b"ready-fee-")
                && (bytes.ends_with(b".intent") || bytes.ends_with(b".borsh"))
                && !name.to_str().is_some_and(|n| self.ready_files.contains(n))
            {
                return Err(bad());
            }
            if let Some(raw) = bytes.strip_prefix(b"funded-action-") {
                let (raw, kind) = std::str::from_utf8(raw).ok().and_then(|s| s.split_once('.')).ok_or_else(bad)?;
                let action = raw.parse::<Hash64>().map_err(|_| bad())?;
                if raw != action.to_string() || !matches!(kind, "intent" | "signed" | "guard" | "witness") {
                    return Err(bad());
                }
                if self.contains(action) || !checked.insert(action) {
                    continue;
                }
                let raw = required(root, &format!("funded-action-{action}.intent"), 64)?;
                let binding = Hash64::from_bytes(raw.try_into().map_err(|_| bad())?);
                let tx = original(root, action, binding, None)?.ok_or_else(bad)?;
                // Legacy named outboxes without resident policy authority can
                // coexist, but can never account for a resident input.
                if tx.payload.starts_with(TAG)
                    || tx
                        .inputs
                        .iter()
                        .any(|i| self.owned.contains(&i.previous_outpoint) || self.inputs.contains(&i.previous_outpoint))
                {
                    return Err(bad());
                }
            }
            for prefix in [
                "minimal-review-payment-",
                "resident-group-member-",
                "minimal-review-funded-",
                "resident-funded-",
                "resident-job-funded-",
                "resident-cycle-lease-funded-",
                "resident-duty-key-funded-",
                "resident-role-funded-",
                "role-enrollment-",
            ] {
                if let Some(raw) = bytes.strip_prefix(prefix.as_bytes()) {
                    let id = std::str::from_utf8(raw).ok().and_then(|s| s.strip_suffix(".borsh")).ok_or_else(bad)?;
                    let action = id.parse::<Hash64>().map_err(|_| bad())?;
                    if id != action.to_string() || !self.contains(action) {
                        return Err(bad());
                    }
                    let signed = required(root, &format!("funded-action-{action}.signed"), MAX_SIGNED)?;
                    if signed.get(64..) != Some(required(root, name.to_str().ok_or_else(bad)?, MAX_SIGNED)?.as_slice()) {
                        return Err(bad());
                    }
                }
            }
        }
        Ok(())
    }
}

fn original(root: &Path, action: Hash64, binding: Hash64, legacy: Option<&str>) -> io::Result<Option<Transaction>> {
    let part = |ext: &str, max| read(root, &format!("funded-action-{action}.{ext}"), max);
    let intent = part("intent", 64)?;
    let guard = part("guard", 512)?;
    let signed = part("signed", MAX_SIGNED)?;
    let witness = part("witness", 64)?;
    if intent.is_none() && guard.is_none() && signed.is_none() && witness.is_none() {
        return Ok(None);
    }
    if intent.as_deref() != Some(binding.as_byte_slice()) {
        return Err(bad());
    }
    let raw = signed.ok_or_else(bad)?;
    let (sum, body) = raw.split_first_chunk::<64>().ok_or_else(bad)?;
    if sum != digest(body).as_byte_slice() {
        return Err(bad());
    }
    let expected = digest(&[b"PALW-SIGNED-1".as_slice(), action.as_byte_slice(), binding.as_byte_slice(), sum].concat());
    if witness.as_ref().is_some_and(|w| w.as_slice() != expected.as_byte_slice()) {
        return Err(bad());
    }
    if let Some(bytes) = guard {
        let (tag, a, b, name): ([u8; 8], Hash64, Hash64, String) = sealed(&bytes)?;
        if &tag != b"PALWINT1"
            || a != action
            || b != binding
            || witness.is_none()
            || name.len() > 255
            || name.contains(['/', '\0'])
            || matches!(name.as_str(), "" | "." | "..")
            || legacy.is_some_and(|n| n != name)
        {
            return Err(bad());
        }
        if name.ends_with(".borsh") {
            check_pin(root, &name, body, false)?;
        }
    }
    let tx: Transaction = borsh::from_slice(body)?;
    if !tx.id_is_current() || borsh::to_vec(&tx)? != body {
        return Err(bad());
    }
    dispatch(root, tx.id(), Hash64::from_bytes(*sum))?;
    Ok(Some(tx))
}

fn check_transaction(tx: &Transaction, key: &Key, points: &[Point], amount: u64, fee: u64, bytes: u64) -> io::Result<()> {
    let script = p2pkh_mldsa87_spk(&kaspa_hashes::blake2b_512_address_payload(key.as_slice()).as_bytes());
    if tx.subnetwork_id != kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE
        || tx.inputs.iter().map(|i| i.previous_outpoint).ne(points.iter().copied())
        || tx.outputs.last().is_none_or(|output| output.value == 0 || output.script_public_key != script)
        || tx.outputs.iter().try_fold(fee, |n, out| n.checked_add(out.value)) != Some(amount)
        || borsh::object_length(tx)? as u64 != bytes
    {
        return Err(bad());
    }
    if points.len() == 1 {
        let mut unsigned = tx.clone();
        unsigned.inputs[0].signature_script.clear();
        unsigned.finalize();
        // The signature hash commits to script and amount. Origin DAA
        // and coinbase eligibility are re-read by the worker, never inferred here.
        kaspa_pq_validator_core::palw_carrier::verify_retained_fee_carrier(
            unsigned,
            UtxoEntry::new(amount, script, 0, false),
            key,
            tx,
        )
        .map_err(|_| bad())?;
    } else {
        // A legacy aggregate only stores the sum. Do not manufacture
        // per-input amounts or treat its signatures as verified for dispatch.
        for i in &tx.inputs {
            let s = &i.signature_script;
            if s.len() != 3 + 4628 + 3 + 2592
                || s[..3] != [0x4d, 0x14, 0x12]
                || s[4630] != 1
                || s[4631..4634] != [0x4d, 0x20, 0x0a]
                || &s[4634..] != key.as_slice()
            {
                return Err(bad());
            }
        }
    }
    Ok(())
}

fn sealed<T: borsh::BorshDeserialize>(raw: &[u8]) -> io::Result<T> {
    let (sum, body) = raw.split_first_chunk::<64>().ok_or_else(bad)?;
    if sum != digest(body).as_byte_slice() {
        return Err(bad());
    }
    borsh::from_slice(body)
}

// Legacy timestamps may be missing after a durable grouped dispatch.
// Validate any such gap against the immutable decision rather than filling
// it here. The worker alone manages retry permits and the full group.
fn dispatch(root: &Path, txid: Hash64, witness: Hash64) -> io::Result<()> {
    let mut stamps = [None; 5];
    for (index, stamp) in stamps.iter_mut().enumerate() {
        if let Some(raw) = read(root, &format!("funded-send-{witness}-{index}"), 8)? {
            *stamp = Some(u64::from_le_bytes(raw.try_into().map_err(|_| bad())?));
        }
    }
    if let Some(pin) = read(root, &format!("funded-member-{txid}"), 1024)? {
        let (tag, tx, w, group, pos, width, dest, prior, limit, prefix): (
            [u8; 8],
            Hash64,
            Hash64,
            Hash64,
            u64,
            u64,
            String,
            u8,
            u8,
            Hash64,
        ) = sealed(&pin)?;
        let prior = usize::from(prior);
        let limit = usize::from(limit);
        if &tag != b"PALWMEM1"
            || tx != txid
            || w != witness
            || pos >= width
            || dest.is_empty()
            || dest.len() > 255
            || limit > 5
            || prior >= limit
        {
            return Err(bad());
        }
        let previous = stamps[..prior].iter().copied().collect::<Option<Vec<_>>>().ok_or_else(bad)?;
        if prefix != digest(&borsh::to_vec(&previous)?) {
            return Err(bad());
        }
        let mut next = prior;
        for slot in 0..5 {
            let Some(row) = read(root, &format!("funded-dispatch-{group}-{slot}"), 1024)? else { continue };
            let (magic, id, target, _parent, index, remaining, at): ([u8; 8], Hash64, String, Option<Hash64>, u8, u8, u64) =
                sealed(&row)?;
            if &magic != b"PALWATT1"
                || id != group
                || target != dest
                || usize::from(index) != slot
                || next != prior + slot
                || next + usize::from(remaining) >= limit
                || stamps[next].is_some_and(|v| v != at)
            {
                return Err(bad());
            }
            stamps[next] = Some(at);
            next += 1;
        }
        if stamps[next..].iter().any(Option::is_some) {
            return Err(bad());
        }
    }
    if stamps.windows(2).any(|w| w[1].is_some() && (w[0].is_none() || w[1] < w[0])) {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(body: &impl borsh::BorshSerialize) -> io::Result<Vec<u8>> {
        let raw = borsh::to_vec(body)?;
        Ok([digest(&raw).as_byte_slice().as_slice(), &raw].concat())
    }

    #[test]
    fn partial_dispatch_never_repairs_or_frees_a_signed_original() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let h = Hash64::from_u64_word;
        let (tx, witness, group) = (h(1), h(2), h(3));
        let prefix = digest(&borsh::to_vec(&Vec::<u64>::new())?);
        let pin = encoded(&(b"PALWMEM1", tx, witness, group, 0u64, 1u64, "local", 0u8, 5u8, prefix))?;
        fs::write(root.join(format!("funded-member-{tx}")), pin)?;
        let path = root.join(format!("funded-dispatch-{group}-0"));
        let row = encoded(&(b"PALWATT1", group, "local", Some(h(4)), 0u8, 4u8, 1234u64))?;
        fs::write(&path, &row)?;
        dispatch(root, tx, witness)?;
        assert!(dispatch(root, tx, h(7)).is_err());
        let clock = root.join(format!("funded-send-{witness}-0"));
        assert!(!clock.exists());
        fs::write(&clock, 1235u64.to_le_bytes())?;
        assert!(dispatch(root, tx, witness).is_err());
        fs::write(clock, 1234u64.to_le_bytes())?;
        fs::write(path, &row[..row.len() - 1])?;
        assert!(dispatch(root, tx, witness).is_err());
        Ok(())
    }

    #[test]
    fn a_guard_or_witness_alone_is_not_an_unused_action() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let h = Hash64::from_u64_word;
        let (action, binding) = (h(7), h(8));
        assert!(original(root, action, binding, None)?.is_none());
        for suffix in ["guard", "witness", "signed", "intent"] {
            let path = root.join(format!("funded-action-{action}.{suffix}"));
            fs::write(&path, binding.as_bytes())?;
            assert!(original(root, action, binding, None).is_err());
            fs::remove_file(path)?;
        }
        Ok(())
    }
}
