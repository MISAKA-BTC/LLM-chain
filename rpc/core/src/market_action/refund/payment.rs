//! Selected-history pages for one source-specific refund. No wallet ID,
//! checkpoint or anticipated output position is sent to the node.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_spk, palw_state_v2::PALW_V2_MAX_PAYOUTS_PER_BLOCK as WIDTH, tx::TransactionOutput,
};

pub const PAYMENT_VIEW: &str = "moe3-refund-payment-v1";
pub const PAGE: usize = 16;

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
            Some(Queue::Coinbase(_)) => Ok(Self::read_key(state, palw_model_refund_payout_key_v1(&transaction))),
            _ => Ok(None),
        }
    }

    pub fn read_key(state: &PalwChainStateV2, key: Hash64) -> Option<(PalwPayoutV2, Self)> {
        let row = *state.pending_payout(&key)?;
        let prefix: Vec<_> = state.pending_payouts_iter().take(WIDTH).map(|(&k, &v)| (k, v)).collect();
        let status = if prefix.iter().any(|(k, _)| *k == key) { Self::Payable(prefix) } else { Self::Queued };
        Some((row, status))
    }

    /// The position is fixed by the entire ordered drain, including
    /// unrelated rows. Another identical contiguous run is ambiguous.
    pub fn output_index(&self, transaction: Hash64, row: PalwPayoutV2, outputs: &[TransactionOutput]) -> io::Result<Option<u32>> {
        self.index_for_key(palw_model_refund_payout_key_v1(&transaction), row, outputs)
    }

    pub fn index_for_key(&self, key: Hash64, row: PalwPayoutV2, outputs: &[TransactionOutput]) -> io::Result<Option<u32>> {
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

#[cfg(test)]
mod tests {
    use super::*;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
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
