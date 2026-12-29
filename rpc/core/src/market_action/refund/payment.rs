//! Selected-history pages for one source-specific refund or market payout. No wallet ID,
//! checkpoint or anticipated output position is sent to the node.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::{PALW_STATE_V2_MODEL_PAYOUT_KEY_PREFIX as MODEL, PALW_V2_MAX_PAYOUTS_PER_BLOCK as WIDTH},
    tx::TransactionOutput,
};

pub const PAYMENT_VIEW: &str = "moe3-refund-payment-v1";
pub const PAGE: usize = 16;

pub const PROCEEDS_VIEW: &str = "moe3-market-proceeds-payment-v1";
// The refund request and this request would otherwise be the same
// three hashes on the wire. Bind both directions to this view.
const PROCEEDS_TAG: [u8; 8] = *b"MOE3PAY1";

/// The exact native key from an independently checked market origin.
/// The prefix alone proves neither the purpose nor the owner of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ProceedsRequest {
    pub tip: Hash64,
    pub start: Hash64,
    pub key: Hash64,
}

impl ProceedsRequest {
    pub fn validate(self) -> io::Result<()> {
        if self.tip == Hash64::default() || self.start == Hash64::default() || self.key.as_byte_slice()[0] != MODEL {
            return Err(InvalidInput.into());
        }
        Ok(())
    }

    pub fn encode(self) -> io::Result<String> {
        self.validate()?;
        Ok(hex::encode(borsh::to_vec(&(PROCEEDS_TAG, self))?))
    }

    pub fn decode(raw: &str) -> io::Result<Self> {
        if raw.len() != 2 * (PROCEEDS_TAG.len() + 3 * 64) {
            return Err(InvalidInput.into());
        }
        let (tag, request): ([u8; 8], Self) = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if tag != PROCEEDS_TAG || request.encode()? != raw {
            return Err(InvalidInput.into());
        }
        Ok(request)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Request {
    pub tip: Hash64,
    pub start: Hash64,
    pub transaction: Hash64,
}

impl Request {
    pub fn encode(self) -> io::Result<String> {
        Ok(hex::encode(borsh::to_vec(&self)?))
    }

    pub fn decode(raw: &str) -> io::Result<Self> {
        if raw.len() != 384 {
            return Err(InvalidInput.into());
        }
        let q: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if q.encode()? != raw || [q.tip, q.start, q.transaction].contains(&Hash64::default()) {
            return Err(InvalidInput.into());
        }
        Ok(q)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Position {
    Deferred(u64),
    Queued,
    Payable(Vec<(Hash64, PalwPayoutV2)>),
}

impl Position {
    pub fn read(state: &PalwChainStateV2, transaction: Hash64) -> io::Result<Option<(PalwPayoutV2, Self)>> {
        match selected_queue(state, transaction)? {
            Some(Queue::Deferred(score, row)) => Ok(Some((row, Self::Deferred(score)))),
            Some(Queue::Coinbase(row)) => {
                let key = palw_model_refund_payout_key_v1(&transaction);
                Ok(Some((row, Self::from_ordered_queue(state, key))))
            }
            _ => Ok(None),
        }
    }

    fn from_ordered_queue(state: &PalwChainStateV2, key: Hash64) -> Self {
        let prefix: Vec<_> = state.pending_payouts_iter().take(WIDTH).map(|(&k, &v)| (k, v)).collect();
        if prefix.iter().any(|(k, _)| *k == key) { Self::Payable(prefix) } else { Self::Queued }
    }

    // Native seller and improvement rows are never deferred refunds.
    pub fn proceeds(state: &PalwChainStateV2, key: Hash64) -> io::Result<Option<(PalwPayoutV2, Self)>> {
        if key.as_byte_slice()[0] != MODEL {
            return Err(InvalidInput.into());
        }
        Ok(state.pending_payout(&key).map(|row| (*row, Self::from_ordered_queue(state, key))))
    }

    pub fn output_index(&self, transaction: Hash64, row: PalwPayoutV2, outputs: &[TransactionOutput]) -> io::Result<Option<u32>> {
        self.find_output(palw_model_refund_payout_key_v1(&transaction), row, outputs, None)
    }

    pub fn proceeds_output_index(&self, key: Hash64, row: PalwPayoutV2, outputs: &[TransactionOutput]) -> io::Result<Option<u32>> {
        if key.as_byte_slice()[0] != MODEL || row.amount == 0 {
            return Err(InvalidInput.into());
        }
        self.find_output(key, row, outputs, None)
    }

    /// Both market readers have the verified payment body. Reopen the
    /// ordered native drain at the same suffix as payout_restore. Only an
    /// includer bounty may follow it. Consensus checks the active fee
    /// policy and prices the bounty, this read establishes no spend right.
    pub fn coinbase_output_index(
        &self,
        key: Hash64,
        row: PalwPayoutV2,
        coinbase: &kaspa_consensus_core::tx::Transaction,
    ) -> io::Result<Option<u32>> {
        if !coinbase.is_coinbase() || !coinbase.inputs.is_empty() || key.as_byte_slice()[0] != MODEL || row.amount == 0 {
            return Err(InvalidInput.into());
        }
        self.find_output(key, row, &coinbase.outputs, Some(&coinbase.payload))
    }

    /// The position is fixed by the entire ordered drain, including
    /// unrelated rows. Another identical contiguous run is ambiguous.
    fn find_output(
        &self,
        key: Hash64,
        row: PalwPayoutV2,
        outputs: &[TransactionOutput],
        payload: Option<&[u8]>,
    ) -> io::Result<Option<u32>> {
        let Self::Payable(prefix) = self else { return Err(InvalidInput.into()) };
        if prefix.len() > WIDTH || prefix.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(InvalidInput.into());
        }
        let rank = prefix.iter().position(|p| *p == (key, row)).ok_or(InvalidInput)?;
        let expected: Vec<_> = prefix.iter().map(|(_, r)| (r.amount, p2pkh_mldsa87_spk(&r.payload.as_bytes()))).collect();
        let mut runs = outputs.windows(expected.len()).enumerate().filter(|(_, run)| {
            run.iter().zip(&expected).all(|(o, (amount, script))| o.value == *amount && &o.script_public_key == script)
        });
        let (start, _) = runs.next().ok_or(InvalidInput)?;
        if runs.next().is_some() {
            return Ok(None);
        }
        if let Some(payload) = payload {
            match &outputs[start + expected.len()..] {
                [] => {}
                [bonus] if bonus.value > 0 => {
                    use kaspa_consensus_core::coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN as PREFIX;
                    let script = &bonus.script_public_key;
                    if payload.get(PREFIX - 3..PREFIX - 1) != Some(script.version().to_le_bytes().as_slice())
                        || usize::from(*payload.get(PREFIX - 1).ok_or(InvalidInput)?) != script.script().len()
                        || payload.get(PREFIX..PREFIX + script.script().len()) != Some(script.script())
                    {
                        return Err(InvalidInput.into());
                    }
                }
                _ => return Err(InvalidInput.into()),
            }
        }
        Ok(Some(u32::try_from(start + rank).map_err(|_| InvalidInput)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Step {
    pub block: Hash64,
    pub parent: Hash64,
    pub root: Hash64,
    pub position: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum End {
    AtTip,
    Continue(Hash64),
    Unaccepted(Hash64),
    Ambiguous(Hash64),
    Credited { payment: Hash64, coinbase: Hash64, index: u32, accepting: Hash64, daa: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Page {
    pub request: Request,
    pub epoch: u64,
    pub generation: u64,
    pub row: PalwPayoutV2,
    pub steps: Vec<Step>,
    pub end: End,
}

impl Page {
    pub fn encode(&self) -> io::Result<Value> {
        self.named(false)
    }

    pub fn named(&self, trade: bool) -> io::Result<Value> {
        Ok(json!({"kind":if trade {super::trade::PAYMENT} else {PAYMENT_VIEW},"page":hex::encode(borsh::to_vec(self)?)}))
    }

    pub fn decode(doc: &Value) -> io::Result<Self> {
        Self::decode_named(doc, false)
    }

    pub fn decode_named(doc: &Value, trade: bool) -> io::Result<Self> {
        let raw = doc["page"].as_str().ok_or(InvalidInput)?;
        // One prefix at most, attached to the last parent only.
        if raw.len() > 12288 {
            return Err(InvalidInput.into());
        }
        let page: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if page.steps.is_empty() || page.steps.len() > PAGE || page.named(trade)? != *doc {
            return Err(InvalidInput.into());
        }
        Ok(page)
    }
}

/// Queue evidence only. Join the first step to the selected origin and
/// pin its row, epoch, generation and branch across all continuations.
/// A credited output does not imply a currently unspent balance.
#[derive(Debug, Clone, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ProceedsPage {
    pub request: ProceedsRequest,
    pub epoch: u64,
    pub generation: u64,
    pub row: PalwPayoutV2,
    pub steps: Vec<Step>,
    pub end: End,
}

impl ProceedsPage {
    fn check(&self) -> io::Result<()> {
        self.request.validate()?;
        let last = self.steps.last().ok_or(InvalidInput)?;
        if self.steps.len() > PAGE
            || self.row.amount == 0
            || self.steps[0].block != self.request.start
            || self.steps[0].parent == Hash64::default()
            || self.steps[0].parent == self.request.tip
        {
            return Err(InvalidInput.into());
        }
        let mut seen = std::collections::BTreeSet::from([Hash64::default(), self.steps[0].parent]);
        let mut parent = self.steps[0].parent;
        for step in &self.steps {
            if step.parent != parent
                || step.root == Hash64::default()
                || !seen.insert(step.block)
                || step.block == self.request.tip && step.block != last.block
            {
                return Err(InvalidInput.into());
            }
            match &step.position {
                Position::Queued => {}
                Position::Payable(prefix)
                    if step.block == last.block
                        && prefix.len() <= WIDTH
                        && prefix.windows(2).all(|w| w[0].0 < w[1].0)
                        && prefix.contains(&(self.request.key, self.row)) => {}
                _ => return Err(InvalidInput.into()),
            }
            parent = step.block;
        }
        if last.block == self.request.tip {
            return if self.end == End::AtTip { Ok(()) } else { Err(InvalidInput.into()) };
        }
        let payable = matches!(last.position, Position::Payable(_));
        match self.end {
            End::Continue(next) if !payable && !seen.contains(&next) => Ok(()),
            End::Ambiguous(next) if payable && !seen.contains(&next) => Ok(()),
            End::Unaccepted(next) if payable && next == self.request.tip && !seen.contains(&next) => Ok(()),
            End::Credited { payment, coinbase, accepting, .. }
                if payable
                    && payment != self.request.tip
                    && payment != accepting
                    && coinbase != Hash64::default()
                    && !seen.contains(&payment)
                    && !seen.contains(&accepting) =>
            {
                Ok(())
            }
            _ => Err(InvalidInput.into()),
        }
    }

    pub fn encode(&self) -> io::Result<Value> {
        self.check()?;
        Ok(json!({"kind":PROCEEDS_VIEW,"page":hex::encode(borsh::to_vec(&(PROCEEDS_TAG, self))?)}))
    }

    pub fn decode(doc: &Value) -> io::Result<Self> {
        let raw = doc["page"].as_str().ok_or(InvalidInput)?;
        if raw.len() > 12288 || doc["kind"] != PROCEEDS_VIEW {
            return Err(InvalidInput.into());
        }
        let (tag, page): ([u8; 8], Self) = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if tag != PROCEEDS_TAG || page.encode()? != *doc {
            return Err(InvalidInput.into());
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn sample_proceeds() -> ProceedsPage {
        let key = Hash64::from_bytes([MODEL; 64]);
        let row = PalwPayoutV2 { payload: h(10), amount: 500 };
        ProceedsPage {
            request: ProceedsRequest { tip: h(5), start: h(2), key },
            epoch: 7,
            generation: 9007199254740993,
            row,
            steps: vec![
                Step { block: h(2), parent: h(1), root: h(12), position: Position::Queued },
                Step { block: h(3), parent: h(2), root: h(13), position: Position::Payable(vec![(key, row)]) },
            ],
            end: End::Credited { payment: h(4), coinbase: h(14), index: 1, accepting: h(5), daa: 27 },
        }
    }

    #[test]
    fn proceeds_and_refunds_have_distinct_queries_and_response_tags() {
        let page = sample_proceeds();
        let q = page.request;
        let raw = q.encode().unwrap();
        assert_eq!(ProceedsRequest::decode(&raw).unwrap(), q);
        assert!(Request::decode(&raw).is_err());
        let refund = Request { tip: q.tip, start: q.start, transaction: q.key };
        assert!(ProceedsRequest::decode(&refund.encode().unwrap()).is_err());
        assert!(ProceedsRequest::decode(&raw.to_ascii_uppercase()).is_err());
        assert!((ProceedsRequest { key: h(9), ..q }).encode().is_err());
        let mut doc = page.encode().unwrap();
        assert_eq!(ProceedsPage::decode(&doc).unwrap(), page);
        doc["kind"] = json!(PAYMENT_VIEW);
        assert!(Page::decode(&doc).is_err());
        assert!(ProceedsPage::decode(&doc).is_err());
        let mut refund_doc =
            Page { request: refund, epoch: page.epoch, generation: page.generation, row: page.row, steps: page.steps, end: page.end }
                .encode()
                .unwrap();
        refund_doc["kind"] = json!(PROCEEDS_VIEW);
        assert!(ProceedsPage::decode(&refund_doc).is_err());
    }

    #[test]
    fn proceeds_require_a_contiguous_page_and_the_original_key_recipient_and_value() {
        let page = sample_proceeds();
        let pos = &page.steps[1].position;
        let key = page.request.key;
        let output = TransactionOutput::new(page.row.amount, p2pkh_mldsa87_spk(&page.row.payload.as_bytes()));
        assert_eq!(pos.proceeds_output_index(key, page.row, std::slice::from_ref(&output)).unwrap(), Some(0));
        assert_eq!(pos.proceeds_output_index(key, page.row, &[output.clone(), output]).unwrap(), None);
        let mut changed = page.clone();
        changed.row.payload = h(11);
        assert!(changed.encode().is_err());
        changed = page.clone();
        changed.row.amount += 1;
        assert!(changed.encode().is_err());
        changed = page.clone();
        changed.steps[1].parent = h(1);
        assert!(changed.encode().is_err());
        changed = page.clone();
        changed.steps[0].position = Position::Deferred(5);
        assert!(changed.encode().is_err());
        changed = page.clone();
        changed.steps[1].position = Position::Queued;
        assert!(changed.encode().is_err());
        changed.end = End::Continue(h(4));
        assert!(changed.encode().is_ok());
        changed.end = End::Continue(h(2));
        assert!(changed.encode().is_err());
        changed = page.clone();
        changed.request.tip = h(4);
        assert!(changed.encode().is_err());
        changed.end = End::Unaccepted(h(4));
        assert!(changed.encode().is_ok());
        let mut bytes = key.as_bytes();
        bytes[63] ^= 1;
        changed.request.key = Hash64::from_bytes(bytes);
        assert!(changed.encode().is_err());
    }

    #[test]
    fn selected_market_drain_excludes_ordinary_outputs_and_binds_the_optional_bounty() {
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_COINBASE, tx::Transaction};
        let page = sample_proceeds();
        let position = &page.steps.last().unwrap().position;
        let key = page.request.key;
        let payout = TransactionOutput::new(page.row.amount, p2pkh_mldsa87_spk(&page.row.payload.as_bytes()));
        let miner = p2pkh_mldsa87_spk(&h(12).as_bytes());
        let bonus = TransactionOutput::new(3, miner.clone());
        let other = TransactionOutput::new(3, p2pkh_mldsa87_spk(&h(13).as_bytes()));
        let mut payload = vec![0; 16];
        payload.extend(miner.version().to_le_bytes());
        payload.push(miner.script().len() as u8);
        payload.extend_from_slice(miner.script());
        payload.push(7);
        let read = |outputs, bytes| {
            let tx = Transaction::new(0, vec![], outputs, 0, SUBNETWORK_ID_COINBASE, 0, bytes);
            position.coinbase_output_index(key, page.row, &tx)
        };
        assert_eq!(read(vec![other.clone(), payout.clone()], payload.clone()).unwrap(), Some(1));
        assert_eq!(read(vec![payout.clone(), bonus.clone()], payload.clone()).unwrap(), Some(0));
        assert_eq!(read(vec![payout.clone(), payout.clone()], payload.clone()).unwrap(), None);
        assert!(read(vec![payout.clone(), other.clone(), bonus.clone()], payload.clone()).is_err());
        assert!(read(vec![payout.clone(), other], payload.clone()).is_err());
        assert!(read(vec![payout.clone(), TransactionOutput::new(0, miner)], payload).is_err());
        assert!(read(vec![payout, bonus], vec![]).is_err());
    }

    #[test]
    fn only_one_whole_drain_can_assign_equal_refund_outputs() {
        let row = PalwPayoutV2 { payload: h(11), amount: 50 };
        let output = |r: PalwPayoutV2| TransactionOutput::new(r.amount, p2pkh_mldsa87_spk(&r.payload.as_bytes()));
        let other = PalwPayoutV2 { payload: h(12), ..row };
        let key = palw_model_refund_payout_key_v1(&h(8));
        let mut prefix = vec![(key, row), (h(2), row), (h(3), other)];
        prefix.sort_by_key(|p| p.0);
        let rank = prefix.iter().position(|p| p.0 == key).unwrap();
        let mut outputs = vec![output(PalwPayoutV2 { amount: 1, ..other })];
        outputs.extend(prefix.iter().map(|p| output(p.1)));
        let position = Position::Payable(prefix.clone());
        assert_eq!(position.output_index(h(8), row, &outputs).unwrap(), Some((rank + 1) as u32));
        assert!(position.output_index(h(9), row, &outputs).is_err());
        assert!(position.output_index(h(8), other, &outputs).is_err());
        outputs.extend(prefix.iter().map(|p| output(p.1)));
        assert_eq!(position.output_index(h(8), row, &outputs).unwrap(), None);
        outputs.truncate(3);
        assert!(position.output_index(h(8), row, &outputs).is_err());
        let mut twins = vec![(key, row), (h(2), row)];
        twins.sort_by_key(|p| p.0);
        let repeated = [output(row), output(row), output(row)];
        assert_eq!(Position::Payable(twins).output_index(h(8), row, &repeated).unwrap(), None);
        prefix.reverse();
        assert!(Position::Payable(prefix).output_index(h(8), row, &outputs).is_err());
        assert!(Position::Payable(vec![]).output_index(h(8), row, &outputs).is_err());
    }
}
