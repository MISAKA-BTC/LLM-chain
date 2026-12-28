//! Reopen the precise accepted POSITION packet on another selected history.
//! The reader supplies the signer from a trusted local review. The node
//! authenticates the location and reports ledger rows, never a spend permit.
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    hashing::tx::hash,
    palw_state_v2::{
        PalwChainStateV2,
        moe3_order::{Order, Side},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use std::io::{self, ErrorKind::InvalidInput};

mod client;
pub mod effect;
pub mod refund;
pub mod proceeds;
pub mod sources;
pub(crate) use client::{header as selected_header, order_payment,trade_payments};
pub use client::{ActionCheckpoint, read_action};

pub const VIEW: &str = "moe3-action-acceptance-v1";
pub const ORDER_STEPS_VIEW: &str = "moe3-action-acceptance-v6";
pub const WINDOW_WRITERS_VIEW: &str = "moe3-action-acceptance-v5";
pub const REFUND_WRITERS_VIEW: &str = "moe3-action-acceptance-v4";
pub const TARGET_VIEW: &str = "moe3-action-acceptance-v3";
pub const ORDERED_VIEW: &str = "moe3-action-acceptance-v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Query {
    pub tip: Hash64,
    pub parent: Hash64,
    pub accepting: Hash64,
    pub child: Hash64,
    pub source: Hash64,
    pub index: u32,
    pub transaction: Hash64,
    pub signed_hash: Hash64,
    pub model: Hash64,
    pub signer: Hash64,
}

impl Query {
    pub fn encode(&self) -> io::Result<String> {
        Ok(hex::encode(borsh::to_vec(self)?))
    }
    pub fn decode(raw: &str) -> io::Result<Self> {
        if raw.len() != 2 * (9 * 64 + 4) {
            return Err(InvalidInput.into());
        }
        let q: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if q.encode()? != raw
            || q.index == 0
            || q.parent == q.accepting
            || [q.parent, q.accepting].contains(&q.child)
            || [q.accepting, q.child].contains(&q.source)
            || [q.tip, q.parent, q.accepting, q.child, q.source, q.transaction, q.signed_hash, q.model, q.signer]
                .contains(&Hash64::default())
        {
            return Err(InvalidInput.into());
        }
        Ok(q)
    }

    pub fn order(&self, tx: &Transaction, genesis: Hash64) -> io::Result<Order> {
        if tx.id() != self.transaction
            || !tx.id_is_current()
            || hash(tx) != self.signed_hash
            || possible_payer(tx) != Some(self.signer)
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.inputs.is_empty()
            || tx.inputs.iter().any(|i| i.signature_script.is_empty())
        {
            return Err(InvalidInput.into());
        }
        let order: Order = borsh::from_slice(tx.payload.get(8..).ok_or(InvalidInput)?)?;
        if order.genesis != genesis
            || order.model != self.model
            || order.payload() != tx.payload
            || terms(order.side).is_none()
            || !order.deposit_matches(self.signer, &tx.outputs)
        {
            return Err(InvalidInput.into());
        }
        Ok(order)
    }
}

// fold_position and batch::accept_cached have different DAA rules.
// Only a negative result can identify a non-writer. A live window does
// not establish authentication, solvency, placement or refund.
fn skipped_window(kind: &str, daa: u64, deadline: u64) -> Option<&'static str> {
    use kaspa_consensus_core::palw_model_market_v1::{PalwModelSellWindowV1, palw_model_sell_window_v1};
    match kind {
        "transfer" | "transferFrom" | "approve" => match palw_model_sell_window_v1(daa, deadline) {
            PalwModelSellWindowV1::Expired => Some("expired"),
            PalwModelSellWindowV1::TooLong { .. } => Some("too-long"),
            PalwModelSellWindowV1::Live => None,
        },
        "limit" | "cancel" | "replace" if daa > deadline => Some("expired"),
        _ => None,
    }
}

fn terms(side: Side) -> Option<(&'static str, u64)> {
    Some(match side {
        Side::Transfer { nonce, .. } => ("transfer", nonce),
        Side::TransferFrom { nonce, .. } => ("transferFrom", nonce),
        Side::Approve { nonce, .. } => ("approve", nonce),
        Side::Limit { nonce, .. } => ("limit", nonce),
        Side::Cancel { nonce, .. } => ("cancel", nonce),
        Side::Replace { nonce, .. } => ("replace", nonce),
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Accounts {
    pub root: Hash64,
    pub signer_nonce: u64,
    pub owner_nonce: u64,
    pub balance: u128,
    pub recipient: Option<u128>,
    pub allowance: u128,
}
impl Accounts {
    pub fn encode(&self) -> io::Result<String> {
        Ok(hex::encode(borsh::to_vec(self)?))
    }

    fn decode(raw: &str) -> io::Result<Self> {
        if raw.len() > 320 {
            return Err(InvalidInput.into());
        }
        let row: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if row.encode()? != raw {
            return Err(InvalidInput.into());
        }
        Ok(row)
    }

    pub fn selected(state: &PalwChainStateV2, signer: Hash64, order: Order) -> io::Result<Self> {
        let (owner, spender, to) = match order.side {
            Side::Transfer { recipient, .. } => (signer, signer, Some(recipient)),
            Side::TransferFrom { owner, recipient, .. } => (owner, signer, Some(recipient)),
            Side::Approve { spender, .. } => (signer, spender, None),
            Side::Limit { .. } | Side::Replace { .. } | Side::Cancel { .. } => (signer, signer, None),
            _ => return Err(InvalidInput.into()),
        };
        let src = state.moe3_position_view(order.model, owner, spender, order.bond)?;
        let recipient = to.map(|id| state.moe3_position_view(order.model, id, id, None)).transpose()?.map(|row| row.balance);
        let signer_nonce = state.moe3_next_nonce(order.model, signer).map_err(|e| io::Error::other(e.to_string()))?;
        Ok(Self {
            root: state.state_root(),
            signer_nonce,
            owner_nonce: src.next_nonce,
            balance: src.balance,
            recipient,
            allowance: src.allowance,
        })
    }
}

/// These are the two entire account observations. Their difference includes
/// every operation at the accepting block, including other signers' actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Snapshot {
    pub epoch: u64,
    pub generation: u64,
    pub daa: u64,
    pub accepted_root: Hash64,
    pub before: Accounts,
    pub after: Accounts,
}
impl Snapshot {
    pub fn encode(&self) -> io::Result<String> {
        Ok(hex::encode(borsh::to_vec(self)?))
    }
    fn decode(raw: &str) -> io::Result<Self> {
        if raw.len() > 1024 {
            return Err(InvalidInput.into());
        }
        let s: Self = borsh::from_slice(&hex::decode(raw).map_err(|_| InvalidInput)?)?;
        if raw != s.encode()?
            || [s.accepted_root, s.before.root, s.after.root].contains(&Hash64::default())
            || s.before.signer_nonce > s.after.signer_nonce
            || s.before.owner_nonce > s.after.owner_nonce
        {
            return Err(InvalidInput.into());
        }
        Ok(s)
    }
}

/// Negative filter only. Under accepted_for_market a successful action must
/// authenticate this exact first key. A matching key is not proof of signature
/// validity, a spendable input, successful application or even a valid order.
/// Keep every unknown candidate. Never choose one witness by txid alone.
pub fn possible_payer(tx: &Transaction) -> Option<Hash64> {
    use kaspa_consensus_core::{
        hashing::sighash_type::SIG_HASH_ALL,
        mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
    };
    fn data<const N: usize>(bytes: &[u8]) -> Option<(&[u8; N], &[u8])> {
        bytes.strip_prefix(&[0x4d, N as u8, (N >> 8) as u8])?.split_first_chunk()
    }
    let (signature, tail) = data::<{ MLDSA87_SIGNATURE_LEN + 1 }>(&tx.inputs.first()?.signature_script)?;
    let (key, end) = data::<MLDSA87_PUBKEY_LEN>(tail)?;
    (end.is_empty() && signature[MLDSA87_SIGNATURE_LEN] == SIG_HASH_ALL.to_u8())
        .then(|| kaspa_hashes::blake2b_512_address_payload(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        hashing::sighash_type::SIG_HASH_ALL,
        mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN},
        tx::{TransactionInput, TransactionOutpoint},
    };
    #[test]
    fn possible_payer_is_only_a_canonical_key_filter() {
        let mut bytes = vec![];
        for n in [MLDSA87_SIGNATURE_LEN + 1, MLDSA87_PUBKEY_LEN] {
            bytes.extend([0x4d, n as u8, (n >> 8) as u8]);
            bytes.resize(bytes.len() + n, 42);
        }
        bytes[3 + MLDSA87_SIGNATURE_LEN] = SIG_HASH_ALL.to_u8();
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(1), 2), bytes, 0, 1);
        let mut tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![]);
        let key = kaspa_hashes::blake2b_512_address_payload(&[42; MLDSA87_PUBKEY_LEN]);
        assert_eq!(possible_payer(&tx), Some(key));
        tx.inputs[0].signature_script.push(0);
        assert_eq!(possible_payer(&tx), None);
        tx.inputs[0].signature_script.pop();
        tx.inputs[0].signature_script[3 + MLDSA87_SIGNATURE_LEN] = 0;
        assert_eq!(possible_payer(&tx), None);
        tx.inputs.clear();
        assert_eq!(possible_payer(&tx), None);
    }
}
