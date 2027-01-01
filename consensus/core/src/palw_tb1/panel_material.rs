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
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_qf1::{TreeKind, TreeRoot},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

pub const PUBLIC_END_REQUEST_TAG: &[u8; 8] = b"QF1PREQ1";
pub const REQUEST_TAG: &[u8; 8] = b"TB1MREQ1";
pub const REPLY_TAG: &[u8; 8] = b"TB1MREP1";
pub const MAX_TRACE_RECORD_BYTES: usize = 4096;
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
    counts: [u64; 4],
    roots: [Hash64; 4],
}

pub struct PublicMaterialTerms {
    descriptor: Option<Hash64>,
    retained: bool,
    pub original: Hash64,
    pub original_block: Hash64,
    chain: [u8;64],
    deadline: u64,
    duty: [u8;64],
    fast:Option<crate::palw_state_v2::court6h::FastCourtWindowV1>,
    startup:Vec<PublicOpening>,
}

fn public_original_duty(chain: [u8; 64], original: Hash64, block: Hash64) -> [u8; 64] {
    Sha3_512::new().chain_update(b"MISAKA/PALW/G14/public-original/v1")
        .chain_update(chain).chain_update(original.as_bytes()).chain_update(block.as_bytes()).finalize().into()
}

fn opening_request_marker(chain: [u8; 64], duty: [u8; 64], block: Hash64, end: u64, body: &[u8]) -> [u8; 64] {
    Sha3_512::new().chain_update(b"MISAKA/PALW/QF1/public-opening-request/v1")
        .chain_update(chain).chain_update(duty).chain_update(block.as_bytes())
        .chain_update(end.to_be_bytes()).chain_update(body).finalize().into()
}

impl PublicMaterialTerms {
    fn supplied_marker(&self, bytes: &[u8]) -> [u8; 64] {
        Sha3_512::new().chain_update(b"MISAKA/PALW/QF1/public-supplied-opening/v1")
            .chain_update(self.chain).chain_update(self.duty).chain_update(self.original_block.as_bytes())
            .chain_update(self.deadline.to_be_bytes()).chain_update(bytes).finalize().into()
    }

    /// The producer still has to validate the actual deposit and both payments.
    pub fn startup_marker(&self, packet: &[u8]) -> Option<[u8; 64]> {
        let bytes = packet.strip_prefix(PUBLIC_END_REQUEST_TAG)?;
        if bytes.len() <= 75 || bytes.get(..64) != Some(self.original.as_byte_slice()) || bytes.get(64..66) != Some(&[0x83, 1])
            || !self.startup.iter().any(|p| p.supplied_packet(self.original, &bytes[75..]).as_deref() == Some(packet))
        { return None; }
        Some(self.supplied_marker(bytes))
    }

    fn hard_open(&self,daa:u64)->bool{!self.startup.is_empty() || self.fast.map_or(daa<self.deadline,|w|w.hard_open())}
    fn batch_fits(&self,daa:u64,count:usize)->bool{self.fast.map_or_else(||batch_fits_before_deadline(daa,count,self.deadline),|w|count>0&&w.filing_open()&&w.material_fits(count))}
    pub fn selected(state: &crate::palw_state_v2::PalwChainStateV2, chain: [u8;64], original: Hash64) -> Option<Self> {
        let (original_block, _) = state.qf1_original_receipt(original)?;
        let (deadline, duty) = if state.qf1_deadlines(original).is_some() {
            let duty = public_original_duty(chain, original, original_block);
            (state.qf1_hard_end(original)?, duty)
        } else {
            let draw = state.qf1_panel_draw(original)?;
            if draw.original_block != original_block || draw.chain != chain || draw.original != original { return None; }
            (draw.deadline, draw.duty)
        };
        Some(Self { startup:state.minimal_supply_probe_coordinates(original).ok()?, fast:state.fast_court_window(original).ok()?, descriptor: state.qf1_winner_trace_descriptor(original), original, original_block, chain, deadline, duty, retained: state.qf1_deadlines(original).is_some() })
    }
}

// Replay the immutable admission marker, not today's filing window or
// the shortened response deadline assigned after admission. All inputs
// survive legitimate release of the Original payload.
pub(crate) fn retained_request_marker(
    chain: [u8; 64], claim: Hash64, original: Hash64, end: u64, packet: &[u8],
) -> Option<[u8; 64]> {
    let body = packet.strip_prefix(PUBLIC_END_REQUEST_TAG)?;
    let duty = public_original_duty(chain, claim, original);
    Some(opening_request_marker(chain, duty, original, end, body))
}

impl OriginalMaterial {
    pub fn from_accepted(original: &Block, expected: Hash64) -> Result<Option<Self>, crate::palw_native_resource_v1::NativeDecodeErrorV1<()>> {
        super::verify_accepted_body(original, expected)?;
        Ok(Self::decode(original))
    }

    pub fn request_terms(&self, block: Hash64, claim: Hash64) -> Option<(Moe2AwardReference, u64)> {
        (self.block == block && self.reference.claim == claim).then_some((self.reference, self.counts[3]))
    }

    pub fn quote_openings(&self, state: &crate::palw_state_v2::PalwChainStateV2, duty: &PublicMaterialTerms,
        tip: Hash64, candidate_daa: u64, openings: &[PublicOpening]) -> Option<[Vec<u8>; 2]> {
        if candidate_daa < state.last_point()?.daa_score || !state.qf1_filing_open_at(duty.original,candidate_daa) { return None; }
        PublicOpening::encode_batch(duty.original, openings)?;
        let mut missing = Vec::with_capacity(openings.len());
        for &position in openings {
            let needed = if position.tile.is_some()
                && state.qf1_opened_position(duty.original, u32::try_from(position.index).ok()?).is_none()
            {
                PublicOpening { tile: None, ..position }
            } else { position };
            if !state.qf1_material_request_exists(duty.original, needed.key(duty.original)) { missing.push(needed); }
        }
        missing.sort_unstable_by_key(|item| (item.wire_tree(), item.wire_index()));
        missing.dedup();
        // Bind every requested coordinate before quoting a prefix. A malformed
        // coordinate is never silently converted into a partial paid request.
        let request = VerifiedMaterialRequest::opening_batch(duty, tip, tip, missing.clone(), true)?;
        let mut case = request.bind_state_material(*self, self.reference, |position| state.qf1_opened_position(duty.original, position))?;
        loop {
            if duty.batch_fits(candidate_daa, missing.len())
                && state.qf1_material_service_fits(duty.original, candidate_daa, missing.len())
                && state.public_opening_charge_after(&case, candidate_daa).is_some() {
                // A free prefix can be requested now, leaving the contended
                // suffix for a fresh quote. When even the first start collides,
                // keep the ordinary non-attributable public request available.
                let free = state.qf1_uncontested_request_prefix(duty.original, candidate_daa, missing.len())?;
                let count = if free == 0 { missing.len() } else { free };
                let packet = PublicOpening::retained_batch(duty.original, &missing[..count])?;
                return Some([packet, self.reference.encode().to_vec()]);
            }
            if state.qf1_opening_exhausted(&case, candidate_daa) {
                return Some([PublicOpening::retained_batch(duty.original, &missing)?, self.reference.encode().to_vec()]);
            }
            // At most 16 coordinates. Keep the first bound case and trim
            // the matching suffix from its byte reservation and wire packet.
            case.additional.pop()?;
            missing.truncate(case.coordinates());
        }
    }

    /// Recheck the exact public deposit and its reference before funded submission.
    /// The caller selects the active profile and view; ordinary transaction validation
    /// authenticates both inputs. This check creates no receipt or reservation.
    pub fn supplied_opening_pair_eligible(
        &self, state: &crate::palw_state_v2::PalwChainStateV2, terms: &PublicMaterialTerms,
        candidate_daa: u64, pair: &[crate::tx::Transaction; 2],
    ) -> bool {
        let [deposit, reference_tx] = pair;
        let Some(parent) = state.last_point() else { return false };
        if candidate_daa < parent.daa_score || (terms.startup.is_empty() && !state.qf1_filing_open_at(terms.original,candidate_daa))
            || state.qf1_court_outcome(terms.original) == Some(crate::palw_state_v2::Qf1CourtOutcome::Refuted)
            || deposit.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || (terms.startup.is_empty() && !state.qf1_service_tail_fits(terms.original, candidate_daa, 0)) { return false; }
        let Some(bytes) = deposit.payload.strip_prefix(PUBLIC_END_REQUEST_TAG) else { return false };
        let Ok(reference) = Moe2AwardReference::from_transactions(std::iter::once(reference_tx)) else { return false };
        let Some(request) = VerifiedMaterialRequest::supplied_request(terms, parent.block, parent.block, candidate_daa, bytes)
            else { return false };
        request.bind_state_material(*self, reference, |pos| state.qf1_opened_position(terms.original, pos))
            .is_some_and(|case| state.public_opening_charge_after(&case, candidate_daa).is_some())
    }

    /// Reconstruct the immutable coordinates from the accepted Original.
    /// A tile uses the separately opened position, never the enclosing tree's
    /// leaf count. The caller supplies the deadline from the applicable turn.
    pub(crate) fn case_at(
        &self, position: PublicOpening, request: Hash64, deadline: u64,
        opened_position: impl FnOnce(u32) -> Option<(u32, Hash64)>,
    ) -> Option<PanelMaterialCase> {
        let (count, root) = if let Some(tile) = position.tile {
            let at = u32::try_from(position.index).ok()?;
            let (count, root) = opened_position(at)?;
            if tile >= count || position.index >= self.counts[3].checked_sub(1)? { return None; }
            (u64::from(count), root)
        } else {
            let slot = position.tree as usize - 1;
            let count = self.counts[slot];
            if position.index >= count || count.checked_next_power_of_two().is_none() { return None; }
            (count, self.roots[slot])
        };
        Some(PanelMaterialCase { request, deadline, attempt: self.reference.attempt,
            root, count, index: position.wire_index()?, pending: true })
    }

    fn decode(original: &Block) -> Option<Self> {
        let reference = Moe2AwardReference::from_transactions(original.transactions.iter()).ok()?;
        let (counts, roots) = Qf1OriginalCarrier::from_block(original).ok()?.counts_and_roots();
        TreeRoot::from_claimed_digest(reference.attempt, TreeKind::Trace, counts[3], roots[3].as_bytes()).ok()?;
        Some(Self { block: original.hash(), reference, counts, roots })
    }
}

pub struct VerifiedMaterialRequest {
    supplied: Option<(Hash64, Vec<u8>)>,
    block: Hash64,
    parent: Hash64,
    original: Hash64,
    original_block: Hash64,
    actor: Hash64,
    index: u64,
    deadline: u64,
    end_offset: Option<u8>,
    openings: Vec<PublicOpening>,
    retain: bool,
}

/// Absolute positions in the four ordered Original commitments. A contiguous
/// range uses consecutive indices; a batch has exactly one canonical ordering.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicOpening {
    pub tree: TreeKind,
    pub index: u64,
    pub tile: Option<u32>,
}

/// A page of authenticated request coordinates in (Original, request key) order.
#[derive(Default)]
pub struct PendingOpeningPage {
    /// Supplier coordinate booked for the prospective carrier DAA, independently of the page cursor.
    pub scheduled: Option<(Hash64, PublicOpening)>,
    pub positions: Vec<(Hash64, PublicOpening)>,
    pub next: Option<Vec<u8>>,
}

impl PublicOpening {
    fn wire_tree(self) -> u8 { if self.tile.is_some() { 5 } else { self.tree as u8 } }

    pub fn wire_index(self) -> Option<u64> {
        match self.tile {
            None => Some(self.index),
            Some(tile) if self.tree == TreeKind::Trace && self.index <= u64::from(u32::MAX) =>
                Some((self.index << 32) | u64::from(tile)),
            _ => None,
        }
    }

    pub fn key(self, original: Hash64) -> Hash64 {
        let mut hash = Sha3_512::new().chain_update(b"MISAKA/PALW/QF1/public-opening/v1")
            .chain_update(original.as_bytes()).chain_update([self.wire_tree()]).chain_update(self.index.to_be_bytes());
        if let Some(tile) = self.tile { hash.update(tile.to_be_bytes()); }
        Hash64::from_bytes(hash.finalize().into())
    }

    fn nested(index: u64) -> Self {
        Self { tree: TreeKind::Trace, index: index >> 32, tile: Some(index as u32) }
    }

    pub fn encode_batch(original: Hash64, openings: &[Self]) -> Option<Vec<u8>> {
        if openings.is_empty() || openings.len() > crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL
            || openings.windows(2).any(|p| (p[0].wire_tree(), p[0].wire_index()) >= (p[1].wire_tree(), p[1].wire_index())) {
            return None;
        }
        let mut wire = [PUBLIC_END_REQUEST_TAG.as_slice(), original.as_byte_slice(), &[0x80, openings.len() as u8]].concat();
        for item in openings {
            wire.push(item.wire_tree());
            wire.extend(item.wire_index()?.to_be_bytes());
        }
        Some(wire)
    }

    /// A consecutive range uses one starting coordinate. A tile range stays
    /// inside one committed position. Both forms expand to the same case keys.
    pub fn retained_batch(original: Hash64, openings: &[Self]) -> Option<Vec<u8>> {
        let mut packet = Self::encode_batch(original, openings)?;
        let first = openings[0];
        let consecutive = openings.len() > 1 && openings.iter().enumerate().all(|(offset, item)| {
            item.tree == first.tree && match (first.tile, item.tile) {
                (None, None) => first.index.checked_add(offset as u64) == Some(item.index),
                (Some(start), Some(tile)) => item.index == first.index && start.checked_add(offset as u32) == Some(tile),
                _ => false,
            }
        });
        let mode = PUBLIC_END_REQUEST_TAG.len() + 64;
        if consecutive {
            packet[mode] = 0x84;
            packet.truncate(mode + 2 + 9);
        } else {
            packet[mode] = 0x82;
        }
        Some(packet)
    }

    /// Decode the exact retained public request for a client-side re-quote.
    /// Legacy and supplied packets have different eligibility rules. A range
    /// must not silently turn into a different batch before signature review.
    pub fn read_retained_batch(original: Hash64, packet: &[u8]) -> Option<Vec<Self>> {
        let (&mode, data) = packet.strip_prefix(PUBLIC_END_REQUEST_TAG.as_slice())?
            .strip_prefix(original.as_byte_slice())?.split_first()?;
        let items = match mode {
            0x82 => Self::read_batch(original, data)?,
            0x84 => Self::read_range(original, data)?,
            _ => return None,
        };
        // Existing clients may send consecutive positions as a full batch.
        // Preserve that accepted encoding as well as compact ranges.
        let encoded = if mode == 0x82 {
            let mut full = Self::encode_batch(original, &items)?;
            full[PUBLIC_END_REQUEST_TAG.len() + 64] = mode;
            full
        } else {
            Self::retained_batch(original, &items)?
        };
        (encoded.as_slice() == packet).then_some(items)
    }

    fn read_range(original: Hash64, bytes: &[u8]) -> Option<Vec<Self>> {
        let (&count, first) = bytes.split_first()?;
        let count = usize::from(count);
        if !(2..=crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL).contains(&count) || first.len() != 9 {
            return None;
        }
        let start = Self::read_batch(original, &[&[1u8][..], first].concat())?[0];
        (0..count).map(|offset| Some(match start.tile {
            Some(tile) => Self { tile: Some(tile.checked_add(offset as u32)?), ..start },
            None => Self { index: start.index.checked_add(offset as u64)?, ..start },
        })).collect()
    }

    pub fn supplied_packet(self, claim: Hash64, bytes: &[u8]) -> Option<Vec<u8>> {
        if bytes.len() > 2 + MAX_TRACE_RECORD_BYTES + 64 * MAX_TRACE_PATH_DEPTH { return None; }
        let mut packet = Self::encode_batch(claim, &[self])?;
        packet[PUBLIC_END_REQUEST_TAG.len() + 64] = 0x83;
        packet.extend_from_slice(bytes);
        Some(packet)
    }

    fn read_batch(original: Hash64, data: &[u8]) -> Option<Vec<Self>> {
        let (&count, fields) = data.split_first()?;
        if count == 0 || usize::from(count) > crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL
            || fields.len() != usize::from(count) * 9 { return None; }
        let mut items = Vec::with_capacity(usize::from(count));
        for row in fields.chunks_exact(9) {
            let index = u64::from_be_bytes(row[1..].try_into().ok()?);
            if row[0] == 5 { items.push(Self::nested(index)); continue; }
            let tree = match row[0] {
                1 => TreeKind::Input, 2 => TreeKind::Answer, 3 => TreeKind::Readout, 4 => TreeKind::Trace, _ => return None,
            };
            items.push(Self { tree, index, tile: None });
        }
        Self::encode_batch(original, &items)?;
        Some(items)
    }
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

fn batch_fits_before_deadline(candidate_daa: u64, count: usize, exclusive_end: u64) -> bool {
    count > 0 && u64::try_from(count).ok().and_then(|count| candidate_daa.checked_add(count))
        .is_some_and(|last| last < exclusive_end)
}

impl VerifiedMaterialRequest {
    /// QF1PREQ1 contains coordinates or an opening, never a PANEL signature.
    /// Use the existing bounded decoders before pricing its independent payer.
    /// The selected duty, deadline and opening remain admission checks.
    pub(crate) fn public_request_shape(body: &[u8]) -> Option<()> {
        let (original, fields) = body.split_first_chunk::<64>()?;
        let original = Hash64::from_bytes(*original);
        let (&mode, data) = fields.split_first()?;
        match mode {
            1 | 2 => (data.len() == 8).then_some(()),
            0x80 | 0x82 => PublicOpening::read_batch(original, data).map(drop),
            0x84 => PublicOpening::read_range(original, data).map(drop),
            0x83 => {
                let (coordinates, opening) = data.split_at_checked(10)?;
                if coordinates[0] != 1 || opening.len() > 2 + MAX_TRACE_RECORD_BYTES + 64 * MAX_TRACE_PATH_DEPTH {
                    return None;
                }
                PublicOpening::read_batch(original, coordinates).map(drop)
            }
            _ => None,
        }
    }

    fn supplied_request(duty: &PublicMaterialTerms, parent: Hash64, block: Hash64, daa: u64, bytes: &[u8]) -> Option<Self> {
        let (original, fields) = bytes.split_first_chunk::<64>()?;
        let index = fields.strip_prefix(&[0x83])?;
        let (coordinates, opening) = index.split_at_checked(10)?;
        if !duty.retained || original != duty.original.as_byte_slice() || coordinates[0] != 1
            || opening.len() > 2 + MAX_TRACE_RECORD_BYTES + 64 * MAX_TRACE_PATH_DEPTH || !duty.hard_open(daa) { return None; }
        let positions=PublicOpening::read_batch(duty.original, coordinates)?;
        if !duty.startup.is_empty() && positions.iter().any(|p|!duty.startup.contains(p)){return None;}
        let mut request = Self::opening_batch(duty, parent, block, positions, true)?;
        request.supplied = Some((duty.descriptor?, opening.to_vec()));
        Some(request)
    }

    pub fn public_end_for_template(duty: &PublicMaterialTerms, parent: Hash64, candidate: &Block) -> Option<(Self, [u8; 64])> {
        let bytes = payload(candidate, PUBLIC_END_REQUEST_TAG)?;
        let (original, fields) = bytes.split_first_chunk::<64>()?;
        let (&offset, index) = fields.split_first()?;
        if offset == 0x83 {
            if !candidate.header.direct_parents().contains(&parent) { return None; }
            let request = Self::supplied_request(duty, parent, candidate.hash(), candidate.header.daa_score, bytes)?;
            let marker = duty.supplied_marker(bytes);
            return Some((request, marker));
        }
        if (duty.retained && !matches!(offset, 0x82 | 0x84)) || (offset == 0x84 && !duty.retained) { return None; }
        if matches!(offset, 0x80 | 0x82 | 0x84) {
            if duty.original.as_bytes() != *original || !duty.hard_open(candidate.header.daa_score.checked_add(1)?)
                || !candidate.header.direct_parents().contains(&parent) { return None; }
            let openings = if offset == 0x84 { PublicOpening::read_range(duty.original, index)? }
                else { PublicOpening::read_batch(duty.original, index)? };
            if !duty.batch_fits(candidate.header.daa_score, openings.len()) { return None; }
            let marker = opening_request_marker(duty.chain, duty.duty, duty.original_block, duty.deadline, bytes);
            return Some((Self::opening_batch(duty, parent, candidate.hash(), openings, matches!(offset, 0x82 | 0x84))?, marker));
        }
        let record = match offset { 1 => PublicEndRecord::End, 2 => PublicEndRecord::LastChunk, _ => return None };
        let index = u64::from_be_bytes(index.try_into().ok()?);
        if duty.original.as_bytes() != *original || !duty.hard_open(candidate.header.daa_score.checked_add(1)?)
            || !candidate.header.direct_parents().contains(&parent) {
            return None;
        }
        let actor = record.request_key(duty.original);
        let marker = Sha3_512::new().chain_update(b"MISAKA/private/QF1/public-end-request/v1")
            .chain_update(duty.chain).chain_update(duty.duty).chain_update(duty.original_block.as_bytes())
            .chain_update(duty.deadline.to_be_bytes()).chain_update(bytes).finalize().into();
        Some((Self { supplied: None, block: candidate.hash(), parent, original: duty.original, original_block: duty.original_block,
            actor, index, deadline: duty.deadline, end_offset: Some(offset), openings: Vec::new(), retain: false }, marker))
    }

    fn opening_batch(duty: &PublicMaterialTerms, parent: Hash64, block: Hash64, openings: Vec<PublicOpening>, retain: bool) -> Option<Self> {
        let first = *openings.first()?;
        Some(Self { supplied: None, block, parent, original: duty.original, original_block: duty.original_block,
            actor: first.key(duty.original), index: first.index, deadline: duty.deadline, end_offset: None, openings, retain })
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
        let (key, signature) = fields.split_first_chunk::<{ crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN }>()?;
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
            supplied: None, block: candidate.hash(),
            parent,
            original: duty.original,
            original_block: duty.original_block,
            actor,
            index,
            deadline: duty.deadline,
            end_offset: None, openings: Vec::new(), retain: false,
        }, message))
    }

    pub fn includes_opening(&self) -> bool { self.supplied.is_some() }

    pub fn actor(&self) -> Hash64 {
        self.actor
    }

    pub fn bind_original(self, original: &Block, reference: Moe2AwardReference) -> Option<MaterialCaseOpened> {
        let material = OriginalMaterial::decode(original)?;
        self.bind_material(material, reference)
    }

    pub fn bind_material(self, material: OriginalMaterial, reference: Moe2AwardReference) -> Option<MaterialCaseOpened> {
        self.bind_state_material(material, reference, |_| None)
    }

    pub fn bind_state_material(self, material: OriginalMaterial, reference: Moe2AwardReference,
        opened_position: impl Fn(u32) -> Option<(u32, Hash64)>) -> Option<MaterialCaseOpened> {
        if material.block != self.original_block || reference.claim != self.original || material.reference != reference {
            return None;
        }
        let make_case = |position| material.case_at(position, self.block, self.deadline, &opened_position);
        let first = self.openings.first().copied().unwrap_or(PublicOpening { tree: TreeKind::Trace, index: self.index, tile: None });
        let case = make_case(first)?;
        if self.end_offset.is_some_and(|offset| case.count.checked_sub(u64::from(offset)) != Some(case.index)) { return None; }
        let mut additional = Vec::new();
        for &opening in self.openings.iter().skip(1) {
            additional.push((opening.key(self.original), make_case(opening)?));
        }
        let supplied = if let Some((descriptor, bytes)) = self.supplied {
            let actor = first.key(self.original);
            let wire = [actor.as_byte_slice(), bytes.as_slice()].concat();
            case.check_reply_bytes(Some(first), actor, Some(descriptor), &wire)?;
            let (_, record, _) = material_opening(&wire)?;
            Some((bytes, opened_tile_root(first, case.count, record)))
        } else { None };
        Some(MaterialCaseOpened { supplied, parent: self.parent, original: self.original, actor: self.actor, case, additional,
            payment: None, reference_payment: None, retain: self.retain, reservation: reference.reservation, indexed: !self.openings.is_empty() })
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
crate::palw_native_resource_v1::native_struct!(PanelMaterialCase; request, deadline, attempt, root, count, index, pending);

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
        self.check_reply_bytes(None, actor, descriptor, payload.strip_prefix(REPLY_TAG)?)
    }

    pub fn check_public_reply(&self, original: Hash64, actor: Hash64, descriptor: Option<Hash64>, payload: &[u8]) -> Option<()> {
        self.check_reply_bytes(self.public_position(original, actor), actor, descriptor, payload.strip_prefix(REPLY_TAG)?)
    }

    fn check_reply_bytes(&self, position: Option<PublicOpening>, actor: Hash64, descriptor: Option<Hash64>, bytes: &[u8]) -> Option<()> {
        let (who, record, path) = material_opening(bytes)?;
        if who != actor || (record.is_empty() && (position.is_none() || descriptor.is_none())) {
            return None;
        }
        if let Some(PublicOpening { index, tile: Some(tile), .. }) = position {
            use crate::palw_artifact::{PalwArtifactMultiproofV1, PalwArtifactOperandV1};
            use crate::palw_qf1::hex64_tiles::{authenticate_tile, TILE_DOMAIN};
            let proof = PalwArtifactMultiproofV1 {
                leaf_count: u32::try_from(self.count).ok()?,
                opened: vec![(tile, PalwArtifactOperandV1 {
                    tensor_name: TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: record.to_vec(),
                })],
                siblings: path.chunks_exact(64).map(|s| Hash64::from_bytes(s.try_into().expect("sibling width"))).collect(),
            };
            return authenticate_tile(&descriptor?.as_bytes(), u32::try_from(index).ok()?, tile, self.root, &proof).ok().map(|_| ());
        }
        let tree = position.map_or(TreeKind::Trace, |position| position.tree);
        if let Some(spec) = descriptor {
            let mut remaining = path;
            crate::palw_qf1::hex64_terminal::verify_work_leaf(
                &spec.as_bytes(), &self.attempt, tree as u8, self.count, self.index, record, self.root, &mut remaining,
            ).ok()?;
            if !remaining.is_empty() { return None; }
        } else {
            let root = TreeRoot::from_claimed_digest(self.attempt, tree, self.count, self.root.as_bytes()).ok()?;
            let depth = self.count.next_power_of_two().ilog2() as usize;
            if path.len() != depth * 64 { return None; }
            let siblings: Vec<[u8; 64]> = path.chunks_exact(64).map(|hash| hash.try_into().unwrap()).collect();
            if !root.verify_opening(self.index, record, &siblings) { return None; }
        }
        Some(())
    }

    pub fn trace_commitment(&self) -> (Hash64, u64) { (self.root, self.count) }
    pub fn deadline(&self) -> u64 { self.deadline }
    pub(crate) fn reserved_reply_bytes(&self) -> u64 {
        let depth = u64::BITS - (self.count - 1).leading_zeros();
        material_reply_max_bytes(depth as usize) as u64
    }

    pub fn public_position(&self, original: Hash64, actor: Hash64) -> Option<PublicOpening> {
        let nested = PublicOpening::nested(self.index);
        if nested.key(original) == actor { return Some(nested); }
        [TreeKind::Input, TreeKind::Answer, TreeKind::Readout, TreeKind::Trace].into_iter()
            .map(|tree| PublicOpening { tree, index: self.index, tile: None }).find(|position| position.key(original) == actor)
    }

    pub fn opening_tree(&self, original: Hash64, actor: Hash64) -> TreeKind {
        self.public_position(original, actor).map_or(TreeKind::Trace, |position| position.tree)
    }

    pub fn trace_root(&self) -> Result<TreeRoot, &'static str> {
        TreeRoot::from_claimed_digest(self.attempt, TreeKind::Trace, self.count, self.root.as_bytes())
    }

    pub fn trace_index(&self) -> u64 { self.index }
    pub fn request_block(&self) -> Hash64 { self.request }
    pub fn attempt(&self) -> [u8; 32] { self.attempt }
}

#[derive(Clone)]
pub struct MaterialCaseOpened {
    pub(crate) supplied: Option<(Vec<u8>, Option<(u32, u32, Hash64)>)>,
    pub(crate) payment: Option<MaterialPayment>,
    pub(crate) reference_payment: Option<MaterialPayment>,
    pub(crate) parent: Hash64,
    pub(crate) original: Hash64,
    pub(crate) actor: Hash64,
    pub(crate) case: PanelMaterialCase,
    pub(crate) additional: Vec<(Hash64, PanelMaterialCase)>,
    pub(crate) retain: bool,
    indexed: bool,
    reservation: Hash64,
}

impl MaterialCaseOpened {
    pub fn funded_capacity_notice(&self) -> bool {
        matches!((self.payment, self.reference_payment), (Some(request), Some(reference))
            if request.fee != 0 && reference.fee != 0 && request.input != reference.input
            && request.transaction != reference.transaction)
    }

    pub fn coordinates(&self) -> usize { self.additional.len() + 1 }

    pub fn unanswered_coordinates(&self) -> usize {
        if self.supplied.is_some() { 0 } else { self.coordinates() }
    }

    pub fn funding_valid(&self, candidate: &Block, lookup: impl FnOnce(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>) -> bool {
        if !self.indexed { return true; }
        candidate.transactions.iter().find(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && tx.payload.starts_with(PUBLIC_END_REQUEST_TAG))
            .is_some_and(|tx| super::qf1_terminal_carrier::Qf1FilingSource::from_transaction(tx, lookup).funding.is_some())
    }

    pub fn request_charge(&self) -> Option<(Hash64, u64)> {
        if !self.indexed { return None; }
        if let Some((bytes, _)) = &self.supplied { return Some((self.reservation, bytes.len() as u64)); }
        let additional = self.additional.iter().map(|(_, case)| case.reserved_reply_bytes()).sum::<u64>();
        Some((self.reservation, self.case.reserved_reply_bytes() + additional))
    }
    pub fn indexed_actors(&self) -> Option<impl Iterator<Item = Hash64> + '_> {
        self.indexed.then(|| std::iter::once(self.actor).chain(self.additional.iter().map(|(actor, _)| *actor)))
    }
}

#[derive(Clone)]
pub struct MaterialCaseAnswered {
    pub(crate) payment: Option<MaterialPayment>,
    pub(crate) reference_payment: Option<MaterialPayment>,
    pub(crate) opening_bytes: Vec<u8>,
    pub(crate) position: Option<(u32, u32, Hash64)>,
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) original: Hash64,
    pub(crate) actor: Hash64,
    pub(crate) request: Hash64,
}

pub fn encode_material_reply(actor: Hash64, record: &[u8], siblings: &[[u8; 64]]) -> Option<Vec<u8>> {
    if record.len() > MAX_TRACE_RECORD_BYTES || siblings.len() > 63 {
        return None;
    }
    let len = (record.len() as u16).to_be_bytes();
    let mut bytes = [REPLY_TAG.as_slice(), actor.as_byte_slice(), &len, record].concat();
    for sibling in siblings {
        bytes.extend_from_slice(sibling);
    }
    Some(bytes)
}

#[derive(Clone, Copy, BorshSerialize, BorshDeserialize)]
pub struct MaterialPayment {
    pub transaction: Hash64,
    pub input: crate::tx::TransactionOutpoint,
    pub payer: Hash64,
    pub fee: u64,
}
crate::palw_native_resource_v1::native_struct!(MaterialPayment; transaction, input, payer, fee);

pub struct VerifiedMaterialPayment {
    block: Hash64,
    tag: [u8; 8],
    receipt: MaterialPayment,
    reference: Option<MaterialPayment>,
}

/// The native UTXO signature covers the material payload. Derive the debit
/// from that same input and change output before the source body can be pruned.
pub fn material_payment(params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2, block: &Block, tag: &[u8; 8],
    mut lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>) -> Option<VerifiedMaterialPayment> {
    let mut carriers = block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && [REQUEST_TAG, PUBLIC_END_REQUEST_TAG, REPLY_TAG].iter().any(|tag| tx.payload.starts_with(tag.as_slice())));
    let tx = carriers.next()?;
    if carriers.next().is_some() || !tx.payload.starts_with(tag) { return None; }
    let mut payment = |tx: &crate::tx::Transaction| {
        let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return None };
        let entry = lookup(&input.previous_outpoint)?;
        let fee = entry.amount.checked_sub(change.value)?;
        let source = super::qf1_terminal_carrier::Qf1FilingSource::from_transaction(tx, |_| Some(entry));
        let (input, payer) = source.funding?;
        Some(MaterialPayment { transaction: source.transaction, input, payer, fee })
    };
    let receipt = payment(tx)?;
    let (source, reference_tx) = Moe2AwardSource::from_transactions_with_carrier(block.transactions.iter()).ok()?;
    super::qf1_terminal_carrier::Qf1TerminalCarrier::check_signed_filing_capacity(params, state, source.reference.claim, tx, reference_tx).ok()?;
    let reference = payment(reference_tx);
    Some(VerifiedMaterialPayment { block: block.hash(), tag: *tag, receipt, reference })
}

impl MaterialCaseOpened {
    pub fn with_payment(mut self, payment: VerifiedMaterialPayment) -> Option<Self> {
        let tag = if self.indexed { PUBLIC_END_REQUEST_TAG } else { REQUEST_TAG };
        if payment.block != self.case.request || payment.tag != *tag { return None; }
        self.payment = Some(payment.receipt);
        self.reference_payment = payment.reference;
        Some(self)
    }
}

impl MaterialCaseAnswered {
    pub fn with_payment(mut self, payment: VerifiedMaterialPayment) -> Option<Self> {
        if payment.block != self.block || payment.tag != *REPLY_TAG { return None; }
        self.payment = Some(payment.receipt);
        self.reference_payment = payment.reference;
        Some(self)
    }
}

pub fn paid_material_carrier(params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2, block: &Block, tag: &[u8; 8],
    lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>) -> bool {
    material_payment(params, state, block, tag, lookup).is_some()
}

/// A supplier turn carries exactly one reply and its funded reference. Keep
/// both IDs through refill so unrelated references can wait for their own block.
#[derive(Clone, Copy)]
pub struct ScheduledSupplierPair {
    pub reply: crate::tx::TransactionId,
    pub reference: crate::tx::TransactionId,
    pub inputs: [crate::tx::TransactionOutpoint; 2],
}

impl ScheduledSupplierPair {
    pub fn conflicts(&self, tx: &crate::tx::Transaction, primary: bool) -> bool {
        if tx.id() == self.reply || tx.id() == self.reference { return false; }
        primary || Moe2AwardReference::is_carrier(tx)
            || tx.inputs.iter().any(|input| self.inputs.contains(&input.previous_outpoint))
    }
}

/// Choose among already native-validated transactions in the local selection.
pub fn scheduled_supplier_reply<'a>(
    params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    daa: u64, transactions: impl Iterator<Item = &'a crate::tx::Transaction> + Clone,
    lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
) -> Option<ScheduledSupplierPair> {
    scheduled_supplier_reply_with_checks(params, state, daa, transactions, lookup, |_| true)
}

/// Template selection reserves the exact reference or reply before
/// authenticating it. A rejected attempt may still have paid for a check.
pub fn scheduled_supplier_reply_with_checks<'a>(
    params: &crate::config::params::Params, state: &crate::palw_state_v2::PalwChainStateV2,
    daa: u64, transactions: impl Iterator<Item = &'a crate::tx::Transaction> + Clone,
    mut lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
    mut permit: impl FnMut(&crate::tx::Transaction) -> bool,
) -> Option<ScheduledSupplierPair> {
    let (claim, actor) = state.qf1_reserved_material_turn_at(daa)?;
    let reservation = state.staged_claim_reservation(claim)?;
    if !state.qf1_marker_turn_at(claim, daa) || state.court_marker_held_by_other(claim, daa) { return None; }
    let case = state.qf1_pending_material_case_at(claim, actor, daa).ok()??;
    let (original, _) = state.qf1_original_receipt(claim)?;
    let funding = state.qf1_current_supplier_reply_funding(claim)?;
    let (_, payer, _) = state.qf1_material_request_supplier(claim, actor)?;
    let amounts = funding.available(params, state, payer, &mut lookup)?;
    let calc = crate::mass::MassCalculator::new_with_consensus_params(params);
    let mut funded_mass = |tx: &crate::tx::Transaction, i: usize| {
        let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return None };
        if input.previous_outpoint != funding.inputs[i] || amounts[i].checked_sub(change.value)? != funding.fees[i] { return None; }
        let entry = lookup(&input.previous_outpoint)?;
        if !permit(tx) { return None; }
        super::qf1_terminal_carrier::Qf1FilingSource::from_transaction(tx, |_| Some(entry.clone())).funding?;
        let storage = calc.calc_contextual_masses(&crate::tx::PopulatedTransaction::new(tx, vec![entry]))?.storage_mass;
        let mass = calc.calc_non_contextual_masses(tx).max().max(storage);
        let required = (u128::from(mass) * u128::from(funding.attribution.relay_sompi_per_kg)).div_ceil(1000);
        (mass <= crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS && u128::from(funding.fees[i]) >= required).then_some(mass)
    };
    let (reference, reference_mass) = transactions.clone().find_map(|tx| {
        let r = Moe2AwardReference::from_transactions([tx]).ok()?;
        if r.claim != claim || r.attempt != case.attempt()
            || r.reservation != reservation || !state.qf1_panel_intake_slot_matches(r.close, r.slot, claim, original) { return None; }
        Some((tx, funded_mass(tx, 1)?))
    })?;
    transactions.filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && tx.payload.strip_prefix(REPLY_TAG.as_slice()).is_some_and(|bytes| bytes.starts_with(actor.as_byte_slice())))
        .find_map(|reply| {
            if funded_mass(reply, 0)?.checked_add(reference_mass)? > funding.attribution.protected_pair_mass { return None; }
            super::qf1_terminal_carrier::Qf1TerminalCarrier::check_signed_filing_capacity(params, state, claim, reply, reference).ok()?;
            state.qf1_check_material_reply_payload(claim, actor, daa, &reply.payload).ok()?.then_some(
                ScheduledSupplierPair { reply: reply.id(), reference: reference.id(), inputs: funding.inputs })
        })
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
    deadline_open:bool,
) -> Option<MaterialCaseAnswered> {
    let (answer, marker) = checked_material_reply(original, actor, case, descriptor, parent, candidate,deadline_open)?;
    (qf1_marker(candidate) == Some(marker)).then_some(answer)
}

pub(crate) fn checked_material_reply(
    original: Hash64, actor: Hash64, case: &PanelMaterialCase, descriptor: Option<Hash64>, parent: Hash64, candidate: &Block, deadline_open:bool,
) -> Option<(MaterialCaseAnswered, [u8; 64])> {
    if !case.pending || !deadline_open || !candidate.header.direct_parents().contains(&parent) {
        return None;
    }
    let bytes = payload(candidate, REPLY_TAG)?;
    case.check_reply_bytes(case.public_position(original, actor), actor, descriptor, bytes)?;
    let marker = material_reply_marker(original, case.request, &[REPLY_TAG.as_slice(), bytes].concat());
    let position = case.public_position(original, actor).and_then(|opening| {
        descriptor?;
        let (_, record, _) = material_opening(bytes)?;
        opened_tile_root(opening, case.count, record)
    });
    Some((MaterialCaseAnswered { payment: None, reference_payment: None, opening_bytes: bytes[64..].to_vec(), position, block: candidate.hash(), parent, original, actor, request: case.request }, marker))
}

pub(super) fn opened_tile_root(opening: PublicOpening, count: u64, record: &[u8]) -> Option<(u32, u32, Hash64)> {
    if opening.tree != TreeKind::Trace || opening.tile.is_some()
        || opening.index >= count.checked_sub(1)? { return None; }
    let at = u32::try_from(opening.index).ok()?;
    if !matches!(record.len(), 78 | 86) || record[0] != 1 || record[1..5] != at.to_le_bytes()
        || record[77] != u8::from(record.len() == 86) { return None; }
    let count = u32::try_from(u64::from_le_bytes(record[5..13].try_into().ok()?)).ok()?;
    (count != 0).then_some((at, count, Hash64::from_bytes(record[13..77].try_into().ok()?)))
}

/// Authenticate directly acquired bytes against the selected Original. A tile
/// needs the already authenticated Trace position record as its parent.
pub fn authenticate_direct_opening(work: &super::qf1_terminal_carrier::HistoryWork, query: PublicOpening,
    parent_record: Option<&[u8]>, payload: &[u8]) -> Option<(Vec<u8>, Vec<[u8; 64]>)> {
    if payload.len() > material_reply_max_bytes(MAX_TRACE_PATH_DEPTH) { return None; }
    let (length, rest) = payload.split_first_chunk::<2>()?;
    let (record, path) = rest.split_at_checked(usize::from(u16::from_be_bytes(*length)))?;
    if record.len() > MAX_TRACE_RECORD_BYTES || path.len() % 64 != 0 || path.len() > MAX_TRACE_PATH_DEPTH * 64 { return None; }
    let tree = query.tree as usize - 1;
    if let Some(tile) = query.tile {
        let (position, count, root) = opened_tile_root(PublicOpening { tile: None, ..query }, work.counts[tree], parent_record?)?;
        use crate::palw_artifact::{PalwArtifactMultiproofV1, PalwArtifactOperandV1};
        use crate::palw_qf1::hex64_tiles::{authenticate_tile, TILE_DOMAIN};
        let proof = PalwArtifactMultiproofV1 {
            leaf_count: count,
            opened: vec![(tile, PalwArtifactOperandV1 { tensor_name: TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: record.to_vec() })],
            siblings: path.chunks_exact(64).map(|s| Hash64::from_bytes(s.try_into().expect("hash width"))).collect(),
        };
        authenticate_tile(&work.descriptor.as_bytes(), position, tile, root, &proof).ok()?;
    } else {
        let mut remaining = path;
        crate::palw_qf1::hex64_terminal::verify_work_leaf(&work.descriptor.as_bytes(), &work.attempt,
            query.tree as u8, work.counts[tree], query.index, record, work.roots[tree], &mut remaining).ok()?;
        if !remaining.is_empty() { return None; }
    }
    Some((record.to_vec(), path.chunks_exact(64).map(|s| s.try_into().expect("hash width")).collect()))
}

fn material_opening(bytes: &[u8]) -> Option<(Hash64, &[u8], &[u8])> {
    let (who, fields) = bytes.split_first_chunk::<64>()?;
    let (len, fields) = fields.split_first_chunk::<2>()?;
    let len = usize::from(u16::from_be_bytes(*len));
    if len > MAX_TRACE_RECORD_BYTES {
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
    block: &'a Block, original: Hash64, actor: Hash64, case: &PanelMaterialCase, descriptor: Option<Hash64>,
    index: u64,
    accepted_in_window:bool,
) -> Option<(&'a [u8], &'a [u8])> {
    if Moe2AwardReference::from_transactions(block.transactions.iter()).ok()?.claim != original {
        return None;
    }
    if case.pending || case.index != index || !accepted_in_window {
        return None;
    }
    let bytes = payload(block, REPLY_TAG)?;
    case.check_reply_bytes(case.public_position(original, actor), actor, descriptor, bytes)?;
    let (_, record, path) = material_opening(bytes)?;
    let marker = material_reply_marker(original, case.request, &[REPLY_TAG.as_slice(), bytes].concat());
    if qf1_marker(block)? != marker {
        return None;
    }
    Some((record, path))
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
    fn supplied_deposit_parser_binds_one_coordinate_claim_and_exclusive_deadline() {
        let id = Hash64::from_u64_word;
        let terms = PublicMaterialTerms { startup:Vec::new(), fast:None,
            descriptor: Some(id(1)), retained: true, original: id(2), original_block: id(3),
            chain: [4; 64], deadline: 12, duty: [5; 64],
        };
        let opening = PublicOpening { tree: TreeKind::Trace, index: 1, tile: None };
        let packet = opening.supplied_packet(terms.original, &[0, 1, 9]).unwrap();
        let mut body = packet.strip_prefix(PUBLIC_END_REQUEST_TAG).unwrap().to_vec();
        let parse = |daa, body: &[u8]| VerifiedMaterialRequest::supplied_request(&terms, id(6), id(7), daa, body);
        assert_eq!(parse(11, &body).unwrap().actor(), opening.key(terms.original));
        assert!(parse(12, &body).is_none());
        body[65] = 2;
        assert!(parse(11, &body).is_none());
        body[65] = 1;
        body[64] = 0x82;
        assert!(parse(11, &body).is_none());
        body[64] = 0x83;
        body[0] ^= 1;
        assert!(parse(11, &body).is_none());
    }

    #[test]
    fn batch_uses_the_carrier_daa_and_last_inclusive_service_slot() {
        assert!(batch_fits_before_deadline(7, 2, 10));
        assert!(!batch_fits_before_deadline(8, 2, 10));
        assert!(!batch_fits_before_deadline(7, 0, 10));
        assert!(!batch_fits_before_deadline(u64::MAX - 1, 2, u64::MAX));
    }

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

#[cfg(test)]
mod retained_request_tests {
    use super::*;

    #[test]
    fn original_material_reopens_each_tree_and_only_the_committed_nested_position() {
        let h = Hash64::from_u64_word;
        let reference = Moe2AwardReference { claim: h(1), attempt: [8; 32], close: h(2), slot: 3, reservation: h(4) };
        let original = OriginalMaterial { block: h(5), reference, counts: [1, 2, 3, 4], roots: [h(6), h(7), h(8), h(9)] };
        for (i, tree) in [TreeKind::Input, TreeKind::Answer, TreeKind::Readout, TreeKind::Trace].into_iter().enumerate() {
            let pos = PublicOpening { tree, index: i as u64, tile: None };
            let case = original.case_at(pos, h(10), 18, |_| unreachable!()).unwrap();
            assert_eq!((case.root, case.count, case.attempt), (original.roots[i], original.counts[i], reference.attempt));
            assert_eq!((case.request, case.deadline, case.index, case.pending), (h(10), 18, pos.index, true));
            assert!(original.case_at(PublicOpening { index: pos.index + 1, ..pos }, h(10), 18, |_| None).is_none());
        }
        let nested = |index, tile| PublicOpening { tree: TreeKind::Trace, index, tile: Some(tile) };
        let pos = nested(2, 6);
        let case = original.case_at(pos, h(11), 19, |i| (i == 2).then_some((7, h(12)))).unwrap();
        assert_eq!((case.root, case.count, case.index), (h(12), 7, pos.wire_index().unwrap()));
        assert!(original.case_at(pos, h(11), 19, |_| None).is_none());
        for bad in [nested(3, 0), nested(2, 7), nested(u64::MAX, 0)] {
            assert!(original.case_at(bad, h(11), 19, |_| Some((7, h(12)))).is_none());
        }
    }

    #[test]
    fn retained_request_roundtrips_only_its_claim_and_canonical_coordinate_form() {
        let claim = Hash64::from_bytes([5; 64]);
        let at = |index, tile| PublicOpening { tree: TreeKind::Trace, index, tile };
        for items in [vec![at(4, None), at(9, None)], vec![at(4, None), at(5, None)],
            vec![at(8, Some(1)), at(8, Some(2))]] {
            let mut packet = PublicOpening::retained_batch(claim, &items).unwrap();
            assert_eq!(PublicOpening::read_retained_batch(claim, &packet).as_ref(), Some(&items));
            assert!(PublicOpening::read_retained_batch(Hash64::default(), &packet).is_none());
            packet.push(0);
            assert!(PublicOpening::read_retained_batch(claim, &packet).is_none());
        }
        let consecutive = [at(3, None), at(4, None)];
        let mut full = PublicOpening::encode_batch(claim, &consecutive).unwrap();
        for mode in [0x80, 0x82, 0x83, 0x84] {
            full[PUBLIC_END_REQUEST_TAG.len() + 64] = mode;
            assert_eq!(PublicOpening::read_retained_batch(claim, &full), (mode == 0x82).then(|| consecutive.to_vec()));
        }
        let mut overflow = PublicOpening::retained_batch(claim, &[at(3, Some(u32::MAX))]).unwrap();
        overflow[PUBLIC_END_REQUEST_TAG.len() + 64..][..2].copy_from_slice(&[0x84, 2]);
        assert!(PublicOpening::read_retained_batch(claim, &overflow).is_none());
    }

    #[test]
    fn retained_marker_uses_the_original_hard_end_and_exact_accepted_encoding() {
        let h = Hash64::from_u64_word;
        let at = |index| PublicOpening { tree: TreeKind::Trace, index, tile: None };
        let pair = [at(2), at(3)];
        let packet = PublicOpening::retained_batch(h(1), &pair).unwrap();
        let mut full = PublicOpening::encode_batch(h(1), &pair).unwrap();
        full[PUBLIC_END_REQUEST_TAG.len() + 64] = 0x82;
        let marker = |chain, claim, block, end, bytes: &[u8]| {
            retained_request_marker(chain, claim, block, end, bytes).unwrap()
        };
        assert!(retained_request_marker([7; 64], h(1), h(2), 80, &packet[8..]).is_none());
        let expected = marker([7; 64], h(1), h(2), 80, &packet);
        let duty = Sha3_512::new().chain_update(b"MISAKA/PALW/G14/public-original/v1")
            .chain_update([7; 64]).chain_update(h(1).as_bytes()).chain_update(h(2).as_bytes()).finalize();
        let historical: [u8; 64] = Sha3_512::new().chain_update(b"MISAKA/PALW/QF1/public-opening-request/v1")
            .chain_update([7; 64]).chain_update(duty).chain_update(h(2).as_bytes())
            .chain_update(80u64.to_be_bytes()).chain_update(&packet[8..]).finalize().into();
        assert_eq!(expected, historical);
        assert_ne!(expected, marker([8; 64], h(1), h(2), 80, &packet));
        assert_ne!(expected, marker([7; 64], h(3), h(2), 80, &packet));
        assert_ne!(expected, marker([7; 64], h(1), h(3), 80, &packet));
        assert_ne!(expected, marker([7; 64], h(1), h(2), 79, &packet));
        assert_ne!(expected, marker([7; 64], h(1), h(2), 80, &full));
    }
}
