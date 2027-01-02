//! Private, zero-price reads under an already paid public-window receipt.
//! Neither message is a receipt for payment or an accusation.
use super::{SignedArchiveMessage, Signer, digest, invalid};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    mldsa87_primitives::MLDSA87_PUBKEY_LEN,
    palw_tb1::panel_material::{MAX_TRACE_PATH_DEPTH, PublicOpening, material_reply_max_bytes},
};
use std::io;

pub const TAG: &[u8; 8] = b"T13OPEN1";
const ASK: &[u8] = b"MISAKA/PALW/COURT/DIRECT/FREE/REQUEST/V1";
const ANSWER: &[u8] = b"MISAKA/PALW/COURT/DIRECT/FREE/RESPONSE/V1";

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Scope {
    pub chain: Hash64,
    pub claim: Hash64,
    pub original: Hash64,
    pub roots: [Hash64; 4],
    pub profile: Hash64,
    // Binds the selected opening block, approval, clock and supply generation.
    pub window: Hash64,
    pub deadline_ms: u64,
    pub provider: Hash64,
}
impl Scope {
    pub fn provider_id(key: &[u8]) -> Hash64 {
        digest(key)
    }
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Read {
    scope: Scope,
    nonce: [u8; 32],
    reader: Vec<u8>,
    coordinates: Vec<u8>,
}

#[derive(BorshSerialize, BorshDeserialize)]
struct Answer {
    request: Hash64,
    // Canonical ordinal is the index into the request's ordered coordinates.
    items: Vec<Option<Vec<u8>>>,
}

pub struct Batch {
    positions: Vec<PublicOpening>,
    provider: Hash64,
    id: Hash64,
}

impl Batch {
    pub fn positions(&self) -> &[PublicOpening] {
        &self.positions
    }
    pub fn request(
        scope: &Scope,
        positions: &[PublicOpening],
        nonce: [u8; 32],
        key: &[u8],
        sign: Signer<'_>,
    ) -> io::Result<(Self, SignedArchiveMessage)> {
        let coordinates = PublicOpening::retained_batch(scope.claim, positions).ok_or_else(|| invalid("noncanonical Court range"))?;
        let read = Read { scope: scope.clone(), nonce, reader: key.to_vec(), coordinates };
        let message = SignedArchiveMessage::new(&read, ASK, sign)?;
        Ok((Self::accept(scope, &message)?, message))
    }

    pub fn accept(scope: &Scope, message: &SignedArchiveMessage) -> io::Result<Self> {
        // No payment authority is attached to the requester's one-use key.
        if message.body.len() > 4096 {
            return Err(invalid("oversized Court read"));
        }
        let read: Read = borsh::from_slice(&message.body)?;
        if read.scope != *scope
            || read.nonce == [0; 32]
            || read.reader.len() != MLDSA87_PUBKEY_LEN
            || Scope::provider_id(&read.reader) == scope.provider
        {
            return Err(invalid("wrong Court request scope or authority"));
        }
        let _: Read = message.verify(ASK, &read.reader)?;
        let positions = PublicOpening::read_retained_batch(scope.claim, &read.coordinates)
            .filter(|items| PublicOpening::retained_batch(scope.claim, items).as_ref() == Some(&read.coordinates))
            .ok_or_else(|| invalid("noncanonical Court openings"))?;
        Ok(Self { positions, provider: scope.provider, id: digest(&message.body) })
    }

    fn check(&self, items: &[Option<Vec<u8>>]) -> io::Result<()> {
        if items.len() != self.positions.len()
            || items.iter().flatten().any(|v| v.is_empty() || v.len() > material_reply_max_bytes(MAX_TRACE_PATH_DEPTH))
        {
            return Err(invalid("missing Court status or malformed extent"));
        }
        Ok(())
    }
    pub fn answer(&self, items: Vec<Option<Vec<u8>>>, sign: Signer<'_>) -> io::Result<SignedArchiveMessage> {
        self.check(&items)?;
        SignedArchiveMessage::new(&Answer { request: self.id, items }, ANSWER, sign)
    }
    pub fn verify(&self, message: &SignedArchiveMessage, provider: &[u8]) -> io::Result<Vec<Option<Vec<u8>>>> {
        if Scope::provider_id(provider) != self.provider || !message.authenticates(ANSWER, provider) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "wrong Court response authority or signature"));
        }
        let reply: Answer = borsh::from_slice(&message.body)?;
        if reply.request != self.id {
            return Err(invalid("Court response names a different request"));
        }
        self.check(&reply.items)?;
        Ok(reply.items)
    }
}
