//! A selected PANEL seat may request a committed trace record. A valid
//! opening of that record resolves the material request without a verdict.
use super::{
    panel_reply_carrier::{PanelReplayDuty, actor_id},
    qf1_original_carrier::{Qf1OriginalCarrier, qf1_marker},
    signatures,
};
use crate::{
    Hash64,
    block::Block,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_qf1::{TreeKind, TreeRoot},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const PUBLIC_END_REQUEST_TAG: &[u8; 8] = b"QF1PREQ1";
pub const REQUEST_TAG: &[u8; 8] = b"TB1MREQ1";
pub const REPLY_TAG: &[u8; 8] = b"TB1MREP1";
const MAX_TRACE_RECORD_BYTES: usize = 4096;
pub const MAX_TRACE_PATH_DEPTH: usize = 63;

/// Includes the outer tag, actor, record length, record and authentication path.
pub const fn material_reply_max_bytes(depth: usize) -> usize {
    assert!(depth <= MAX_TRACE_PATH_DEPTH);
    REPLY_TAG.len() + 64 + 2 + MAX_TRACE_RECORD_BYTES + depth * 64
}
pub const MATERIAL_REQUEST_DOMAIN: &[u8] = b"MISAKA/private/TB1/QF1/material-request/v1";

fn payload<'a>(block: &'a Block, tag: &[u8; 8]) -> Option<&'a [u8]> {
    let mut carriers = block.transactions.iter().filter_map(|tx| {
        (tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).then_some(())?;
        tx.payload.strip_prefix(tag)
    });
    let bytes = carriers.next()?;
    carriers.next().is_none().then_some(bytes)
}

pub fn material_request_message(duty: &PanelReplayDuty, actor: Hash64, index: u64) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(MATERIAL_REQUEST_DOMAIN)
        .chain_update(duty.chain)
        .chain_update(duty.duty)
        .chain_update(duty.original.as_bytes())
        .chain_update(duty.deadline.to_be_bytes())
        .chain_update(actor.as_bytes())
        .chain_update(index.to_be_bytes())
        .finalize()
        .into()
}

pub fn encode_material_request(key: &MLDSA87VerificationKey, index: u64, signature: &MLDSA87Signature) -> Vec<u8> {
    [REQUEST_TAG.as_slice(), &index.to_be_bytes(), key.as_slice(), signature.as_slice()].concat()
}

/// Fields used by material requests, extracted after native header and body authentication.
#[derive(Clone, Copy)]
pub struct OriginalMaterial {
    block: Hash64,
    reference: Moe2AwardReference,
    count: u64,
    root: Hash64,
}

impl OriginalMaterial {
    pub fn from_accepted(original: &Block, expected: Hash64) -> Result<Option<Self>, crate::palw_native_resource_v1::NativeDecodeErrorV1<()>> {
        super::verify_accepted_body(original, expected)?;
        Ok(Self::decode(original))
    }

    pub fn request_terms(&self, block: Hash64, claim: Hash64) -> Option<(Moe2AwardReference, u64)> {
        (self.block == block && self.reference.claim == claim).then_some((self.reference, self.count))
    }

    fn decode(original: &Block) -> Option<Self> {
        let reference = Moe2AwardReference::from_transactions(original.transactions.iter()).ok()?;
        let body = Qf1OriginalCarrier::from_block(original).ok()?.body;
        let count = u64::from_le_bytes(body[24..32].try_into().ok()?);
        let root = Hash64::from_bytes(body[224..288].try_into().ok()?);
        TreeRoot::from_claimed_digest(reference.attempt, TreeKind::Trace, count, root.as_bytes()).ok()?;
        Some(Self { block: original.hash(), reference, count, root })
    }
}

pub struct VerifiedMaterialRequest {
    block: Hash64,
    parent: Hash64,
    original: Hash64,
    original_block: Hash64,
    actor: Hash64,
    index: u64,
    deadline: u64,
    end_offset: Option<u8>,
}

/// Two shared positions per Original. Requesters pay their own transaction fee;
/// a second requester can consume the published response for the same position.
#[derive(Clone, Copy)]
pub enum PublicEndRecord { End = 1, LastChunk = 2 }

impl PublicEndRecord {
    pub fn encode(self, original: Hash64, index: u64) -> Vec<u8> {
        [PUBLIC_END_REQUEST_TAG.as_slice(), original.as_byte_slice(), &[self as u8], &index.to_be_bytes()].concat()
    }

    pub fn request_key(self, original: Hash64) -> Hash64 {
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/private/QF1/public-end-position/v1")
            .chain_update(original.as_bytes()).chain_update([self as u8]).finalize().into())
    }
}

impl VerifiedMaterialRequest {
    pub fn public_end_for_template(duty: &PanelReplayDuty, parent: Hash64, candidate: &Block) -> Option<(Self, [u8; 64])> {
        let bytes = payload(candidate, PUBLIC_END_REQUEST_TAG)?;
        let (original, fields) = bytes.split_first_chunk::<64>()?;
        let (&offset, index) = fields.split_first()?;
        let record = match offset { 1 => PublicEndRecord::End, 2 => PublicEndRecord::LastChunk, _ => return None };
        let index = u64::from_be_bytes(index.try_into().ok()?);
        if duty.original.as_bytes() != *original || candidate.header.daa_score.checked_add(1)? >= duty.deadline
            || !candidate.header.direct_parents().contains(&parent) {
            return None;
        }
        let actor = record.request_key(duty.original);
        let marker = Sha3_512::new().chain_update(b"MISAKA/private/QF1/public-end-request/v1")
            .chain_update(duty.chain).chain_update(duty.duty).chain_update(duty.original_block.as_bytes())
            .chain_update(duty.deadline.to_be_bytes()).chain_update(bytes).finalize().into();
        Some((Self { block: candidate.hash(), parent, original: duty.original, original_block: duty.original_block,
            actor, index, deadline: duty.deadline, end_offset: Some(offset) }, marker))
    }

    pub fn verify(duty: &PanelReplayDuty, parent: Hash64, candidate: &Block) -> Option<Self> {
        let (request, marker) = Self::for_template(duty, parent, candidate)?;
        (qf1_marker(candidate) == Some(marker)).then_some(request)
    }

    pub fn for_template(duty: &PanelReplayDuty, parent: Hash64, candidate: &Block) -> Option<(Self, [u8; 64])> {
        if candidate.header.daa_score >= duty.deadline || !candidate.header.direct_parents().contains(&parent) {
            return None;
        }
        let (index, fields) = payload(candidate, REQUEST_TAG)?.split_first_chunk::<8>()?;
        let index = u64::from_be_bytes(*index);
        let (key, signature) = fields.split_first_chunk::<2592>()?;
        let key = MLDSA87VerificationKey::new(*key);
        let actor = actor_id(&key);
        if !duty.selected.contains(&actor) {
            return None;
        }
        let message = material_request_message(duty, actor, index);
        if !signatures::verify(&key, signature, &message, MATERIAL_REQUEST_DOMAIN) {
            return None;
        }
        Some((Self {
            block: candidate.hash(),
            parent,
            original: duty.original,
            original_block: duty.original_block,
            actor,
            index,
            deadline: duty.deadline,
            end_offset: None,
        }, message))
    }

    pub fn actor(&self) -> Hash64 {
        self.actor
    }

    pub fn bind_original(self, original: &Block, reference: Moe2AwardReference) -> Option<MaterialCaseOpened> {
        let material = OriginalMaterial::decode(original)?;
        self.bind_material(material, reference)
    }

    pub fn bind_material(self, material: OriginalMaterial, reference: Moe2AwardReference) -> Option<MaterialCaseOpened> {
        let OriginalMaterial { block, reference: accepted, count, root } = material;
        if block != self.original_block || reference.claim != self.original || accepted != reference || self.index >= count
            || self.end_offset.is_some_and(|offset| count.checked_sub(u64::from(offset)) != Some(self.index)) {
            return None;
        }
        Some(MaterialCaseOpened {
            parent: self.parent,
            original: self.original,
            actor: self.actor,
            case: PanelMaterialCase {
                request: self.block,
                deadline: self.deadline,
                attempt: reference.attempt,
                root,
                count,
                index: self.index,
                pending: true,
            },
        })
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct PanelMaterialCase {
    pub(crate) request: Hash64,
    pub(crate) deadline: u64,
    pub(crate) attempt: [u8; 32],
    pub(crate) root: Hash64,
    pub(crate) count: u64,
    pub(crate) index: u64,
    pub(crate) pending: bool,
}

impl PanelMaterialCase {
    /// Select just the requested record from a producer's retained End disclosure.
    /// The case contains the accepted trace commitment even after Original pruning.
    pub fn end_reply(&self, actor: Hash64, disclosure: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
        use crate::palw_qf1::terminal::{END_BYTES, LAST_CHUNK_BYTES};
        use std::io::{Error, ErrorKind};
        let invalid = |why| Error::new(ErrorKind::InvalidData, why);
        let root = TreeRoot::from_claimed_digest(self.attempt, TreeKind::Trace, self.count, self.root.as_bytes()).map_err(invalid)?;
        let path_len = self.count.next_power_of_two().ilog2() as usize * 64;
        let chunk_len = LAST_CHUNK_BYTES + path_len;
        let (start, len) = match self.count.checked_sub(self.index) {
            Some(2) => (0, LAST_CHUNK_BYTES),
            Some(1) => (chunk_len, END_BYTES),
            _ => return Ok(None),
        };
        if disclosure.len() != chunk_len + END_BYTES + path_len {
            return Err(invalid("unexpected length for retained QF1 End disclosure"));
        }
        let (record, path) = disclosure[start..start + len + path_len].split_at(len);
        let siblings: Vec<[u8; 64]> = path.chunks_exact(64).map(|hash| hash.try_into().unwrap()).collect();
        if !root.verify_opening(self.index, record, &siblings) {
            return Err(invalid("retained record differs from the requested QF1 trace opening"));
        }
        encode_material_reply(actor, record, &siblings).map(Some).ok_or_else(|| invalid("invalid QF1 reply encoding"))
    }

    /// Check a prepared winner reply against the pending request before funding publication.
    pub fn check_winner_reply(&self, actor: Hash64, descriptor: Hash64, payload: &[u8]) -> Option<()> {
        self.check_material_payload(actor, Some(descriptor), payload)
    }

    pub(crate) fn check_material_payload(&self, actor: Hash64, descriptor: Option<Hash64>, payload: &[u8]) -> Option<()> {
        self.check_reply_bytes(actor, descriptor, payload.strip_prefix(REPLY_TAG)?)
    }

    fn check_reply_bytes(&self, actor: Hash64, descriptor: Option<Hash64>, bytes: &[u8]) -> Option<()> {
        let (who, record, path) = material_opening(bytes)?;
        if who != actor {
            return None;
        }
        if let Some(spec) = descriptor {
            let mut remaining = path;
            crate::palw_qf1::hex64_terminal::verify_work_leaf(
                &spec.as_bytes(), &self.attempt, 4, self.count, self.index, record, self.root, &mut remaining,
            ).ok()?;
            if !remaining.is_empty() { return None; }
        } else {
            let root = TreeRoot::from_claimed_digest(self.attempt, TreeKind::Trace, self.count, self.root.as_bytes()).ok()?;
            let depth = self.count.next_power_of_two().ilog2() as usize;
            if path.len() != depth * 64 { return None; }
            let siblings: Vec<[u8; 64]> = path.chunks_exact(64).map(|hash| hash.try_into().unwrap()).collect();
            if !root.verify_opening(self.index, record, &siblings) { return None; }
        }
        Some(())
    }

    pub fn trace_commitment(&self) -> (Hash64, u64) { (self.root, self.count) }
    pub fn deadline(&self) -> u64 { self.deadline }
    pub fn trace_index(&self) -> u64 { self.index }
    pub fn request_block(&self) -> Hash64 { self.request }
    pub fn attempt(&self) -> [u8; 32] { self.attempt }
}

#[derive(Clone)]
pub struct MaterialCaseOpened {
    pub(crate) parent: Hash64,
    pub(crate) original: Hash64,
    pub(crate) actor: Hash64,
    pub(crate) case: PanelMaterialCase,
}

#[derive(Clone)]
pub struct MaterialCaseAnswered {
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) original: Hash64,
    pub(crate) actor: Hash64,
    pub(crate) request: Hash64,
}

pub fn encode_material_reply(actor: Hash64, record: &[u8], siblings: &[[u8; 64]]) -> Option<Vec<u8>> {
    if record.is_empty() || record.len() > MAX_TRACE_RECORD_BYTES || siblings.len() > 63 {
        return None;
    }
    let len = (record.len() as u16).to_be_bytes();
    let mut bytes = [REPLY_TAG.as_slice(), actor.as_byte_slice(), &len, record].concat();
    for sibling in siblings {
        bytes.extend_from_slice(sibling);
    }
    Some(bytes)
}

pub fn material_reply_marker(original: Hash64, request: Hash64, payload: &[u8]) -> [u8; 64] {
    Sha3_512::new()
        .chain_update(b"MISAKA/private/TB1/QF1/material-reply/v1")
        .chain_update(original.as_bytes())
        .chain_update(request.as_bytes())
        .chain_update(payload)
        .finalize()
        .into()
}

pub(crate) fn material_reply_actor(candidate: &Block) -> Option<Hash64> {
    let (actor, _) = payload(candidate, REPLY_TAG)?.split_first_chunk::<64>()?;
    Some(Hash64::from_bytes(*actor))
}

pub(crate) fn verify_material_reply(
    original: Hash64,
    actor: Hash64,
    case: &PanelMaterialCase,
    descriptor: Option<Hash64>,
    parent: Hash64,
    candidate: &Block,
) -> Option<MaterialCaseAnswered> {
    let (answer, marker) = checked_material_reply(original, actor, case, descriptor, parent, candidate)?;
    (qf1_marker(candidate) == Some(marker)).then_some(answer)
}

pub(crate) fn checked_material_reply(
    original: Hash64, actor: Hash64, case: &PanelMaterialCase, descriptor: Option<Hash64>, parent: Hash64, candidate: &Block,
) -> Option<(MaterialCaseAnswered, [u8; 64])> {
    if !case.pending || candidate.header.daa_score >= case.deadline || !candidate.header.direct_parents().contains(&parent) {
        return None;
    }
    let bytes = payload(candidate, REPLY_TAG)?;
    case.check_reply_bytes(actor, descriptor, bytes)?;
    let marker = material_reply_marker(original, case.request, &[REPLY_TAG.as_slice(), bytes].concat());
    Some((MaterialCaseAnswered { block: candidate.hash(), parent, original, actor, request: case.request }, marker))
}

fn material_opening(bytes: &[u8]) -> Option<(Hash64, &[u8], &[u8])> {
    let (who, fields) = bytes.split_first_chunk::<64>()?;
    let (len, fields) = fields.split_first_chunk::<2>()?;
    let len = usize::from(u16::from_be_bytes(*len));
    if !(1..=MAX_TRACE_RECORD_BYTES).contains(&len) {
        return None;
    }
    let (record, path) = fields.split_at_checked(len)?;
    if path.len() % 64 != 0 || path.len() > MAX_TRACE_PATH_DEPTH * 64 {
        return None;
    }
    Some((Hash64::from_bytes(*who), record, path))
}

/// Read the marked reply for this resolved request. The signer also checks the
/// position and both paths against the selected Original before using them.
pub(crate) fn answered_opening<'a>(
    block: &'a Block, original: Hash64, case: &PanelMaterialCase, from_end: u64,
) -> Option<(&'a [u8], &'a [u8])> {
    if case.pending || case.index.checked_add(from_end)? != case.count { return None; }
    answered_record(block, original, case.request, case.deadline)
}

/// All references authenticated by the original reply survive material-case compaction.
pub(crate) fn answered_record(
    block: &Block, original: Hash64, request: Hash64, deadline: u64,
) -> Option<(&[u8], &[u8])> {
    if Moe2AwardReference::from_transactions(block.transactions.iter()).ok()?.claim != original
        || block.header.daa_score >= deadline { return None; }
    let bytes = payload(block, REPLY_TAG)?;
    let (_, record, path) = material_opening(bytes)?;
    let marker = material_reply_marker(original, request, &[REPLY_TAG.as_slice(), bytes].concat());
    if qf1_marker(block)? != marker {
        return None;
    }
    Some((record, path))
}

#[cfg(test)]
mod winner_reply_capacity_tests {
    use super::*;
    use crate::palw_qf1::hex64_terminal::hash;

    #[test]
    fn court_accepts_maximum_committed_record_even_before_its_semantics_are_judged() {
        let actor = Hash64::from_u64_word(1);
        let spec = Hash64::from_u64_word(2);
        let attempt = [3; 32];
        for len in [MAX_TRACE_RECORD_BYTES, MAX_TRACE_RECORD_BYTES + 1] {
            let record = vec![4; len];
            let leaf = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[4], &0u64.to_le_bytes(), &record]);
            let root = hash(b"MISAKA/PALW/TIR/hex64-work/root/v1",
                &[spec.as_byte_slice(), &attempt, &[4], &1u64.to_le_bytes(), leaf.as_byte_slice()]);
            let case = PanelMaterialCase { request: actor, deadline: 10, attempt, root, count: 1, index: 0, pending: true };
            let payload = [REPLY_TAG.as_slice(), actor.as_byte_slice(), &(len as u16).to_be_bytes(), &record].concat();
            assert_eq!(case.check_winner_reply(actor, spec, &payload).is_some(), len == MAX_TRACE_RECORD_BYTES);
            assert_eq!(payload.len() <= material_reply_max_bytes(0), len == MAX_TRACE_RECORD_BYTES);
        }
    }
}
