use super::error::ConversionError;
use crate::convert::header::{HeaderFormat, Versioned};
use crate::pb as protowire;
use kaspa_consensus_core::header::Header;
use std::sync::Arc;

// ----------------------------------------------------------------------------
// consensus_core to protowire
// ----------------------------------------------------------------------------

impl From<(HeaderFormat, &Vec<Arc<Header>>)> for protowire::PruningPointProofHeaderArray {
    fn from(value: (HeaderFormat, &Vec<Arc<Header>>)) -> Self {
        let (header_format, v) = value;
        Self { headers: v.iter().map(|header| (header_format, header.as_ref()).into()).collect() }
    }
}

// ----------------------------------------------------------------------------
// protowire to consensus_core
// ----------------------------------------------------------------------------

impl TryFrom<Versioned<protowire::PruningPointProofHeaderArray>> for Vec<Arc<Header>> {
    type Error = ConversionError;

    fn try_from(value: Versioned<protowire::PruningPointProofHeaderArray>) -> Result<Self, Self::Error> {
        let Versioned(header_format, v) = value;
        v.headers.into_iter().map(|x| Versioned(header_format, x).try_into().map(Arc::new)).collect()
    }
}

use crate::common::ProtocolError;
use kaspa_consensus_core::{BlockHash, pruning::PruningPointProof};
use prost::Message;
use protowire::{PruningPointProofMessage, PruningPointProofPage, RequestPruningPointProofMessage};
use std::collections::HashMap;

// Even a compressible response must fit after decompression, including its envelope.
use crate::core::connection_handler::P2P_MAX_MESSAGE_SIZE as LEGACY_FRAME_BYTES;

fn embedded_size(tag: u32, bytes: usize) -> usize {
    prost::encoding::key_len(tag) + prost::length_delimiter_len(bytes) + bytes
}

/// Count the exact uncompressed protobuf body one header at a time. The
/// immutable native proof is reused for encoding only after the full check.
fn legacy_fits(format: HeaderFormat, proof: &PruningPointProof, response_id: u32, limit: usize) -> bool {
    let envelope = protowire::KaspadMessage { response_id, ..Default::default() }.encoded_len();
    let mut bytes = 0;
    for level in proof {
        let mut level_bytes = 0;
        for header in level {
            let size = protowire::BlockHeader::from((format, header.as_ref())).encoded_len();
            level_bytes += embedded_size(1, size);
            if bytes + level_bytes > limit {
                return false;
            }
        }
        bytes += embedded_size(1, level_bytes);
        if bytes > limit {
            return false;
        }
    }
    // KaspadMessage.pruningPointProof is field 49.
    envelope + embedded_size(49, bytes) <= limit
}

pub fn legacy_proof_response(
    format: HeaderFormat,
    proof: &PruningPointProof,
    response_id: u32,
) -> Result<PruningPointProofMessage, ProtocolError> {
    if !legacy_fits(format, proof, response_id, LEGACY_FRAME_BYTES) {
        return Err(ProtocolError::LocalNativeResourceUnavailable(
            "pruning proof exceeds the legacy P2P frame limit; peer must request pages".into(),
        ));
    }
    Ok(PruningPointProofMessage { headers: proof.iter().map(|level| (format, level).into()).collect(), page: None })
}

/// Some fields are version-gated in the hash. Never silently replace a
/// later slot with different decoded fields under the same identity.
pub(super) fn intern_header(cache: &mut HashMap<BlockHash, Arc<Header>>, header: Header) -> Result<Arc<Header>, ConversionError> {
    let shared = match cache.entry(header.hash) {
        std::collections::hash_map::Entry::Occupied(entry) => {
            if entry.get().as_ref() != &header {
                return Err(ConversionError::General);
            }
            entry.into_mut()
        }
        std::collections::hash_map::Entry::Vacant(entry) => entry.insert(Arc::new(header)),
    };
    Ok(shared.clone())
}

// Transport budgets, independent of native validation. Allow all u8 levels at
// 2*m slots (current m=1000). No remote size controls an allocation up front.
const MAX_LEVELS: usize = 256;
const MAX_SLOTS: usize = MAX_LEVELS * 2000;
const PAGE_BYTES: usize = 8 << 20;
const MAX_BYTES: usize = 2 << 30;
const MAX_PAGES: usize = 1024;
const INVALID: ProtocolError = ProtocolError::Other("invalid pruning proof page");

// Called only by the transport debug callback. Count wire slots, including
// repeated headers, without cloning headers or retaining any send resources.
struct ProofSendShape {
    response_field_bytes: usize,
    response_varint_bytes: usize,
    with_palw: usize,
    without_palw: usize,
    palw_bytes: usize,
    with_gc2: usize,
    levels: [usize; MAX_LEVELS],
    level_count: usize,
}

impl ProofSendShape {
    fn new(proof: &PruningPointProofMessage, response_id: u32) -> Self {
        // Proto3 omits the entire default-valued field, including its tag.
        let response_field_bytes = protowire::KaspadMessage { response_id, ..Default::default() }.encoded_len();
        let mut shape = Self {
            response_field_bytes,
            response_varint_bytes: response_field_bytes.saturating_sub(prost::encoding::key_len(101)),
            with_palw: 0,
            without_palw: 0,
            palw_bytes: 0,
            with_gc2: 0,
            levels: [0; MAX_LEVELS],
            level_count: proof.headers.len(),
        };
        if let Some(page) = &proof.page {
            // level_lengths describes the full proof. Account only for the
            // intersection with this page, retaining empty levels in the trace.
            shape.level_count = page.level_lengths.len();
            let mut skip = page.offset as usize;
            let mut remaining = page.headers.len();
            for (count, &length) in shape.levels.iter_mut().zip(&page.level_lengths) {
                *count = (length as usize).saturating_sub(skip).min(remaining);
                remaining -= *count;
                skip = skip.saturating_sub(length as usize);
            }
            shape.count(&page.headers);
        } else {
            for (i, level) in proof.headers.iter().enumerate() {
                if let Some(count) = shape.levels.get_mut(i) {
                    *count = level.headers.len();
                }
                shape.count(&level.headers);
            }
        }
        shape
    }

    fn count(&mut self, headers: &[protowire::BlockHeader]) {
        for header in headers {
            if header.palw_commitment.is_empty() {
                self.without_palw += 1;
            } else {
                self.with_palw += 1;
                self.palw_bytes = self.palw_bytes.saturating_add(header.palw_commitment.len());
            }
            self.with_gc2 += usize::from(!header.gc2_extension.is_empty());
        }
    }

    fn sent_per_level(&self) -> &[usize] {
        &self.levels[..self.level_count.min(MAX_LEVELS)]
    }
}

pub(crate) fn trace_proof_send(send: u64, format: HeaderFormat, proof: &PruningPointProofMessage, response_id: u32) {
    let shape = ProofSendShape::new(proof, response_id);
    let format = match format {
        HeaderFormat::Legacy => "legacy",
        HeaderFormat::Compressed => "compressed",
    };
    kaspa_core::memory_budget::transport_trace(format_args!(
        "event=pruning_proof send={send} paged={} header_format={format} response_field_bytes={} response_varint_bytes={} \
         with_palw={} without_palw={} palw_bytes={} with_gc2={} level_count={} sent_per_level={:?}",
        proof.page.is_some(), shape.response_field_bytes, shape.response_varint_bytes, shape.with_palw, shape.without_palw,
        shape.palw_bytes, shape.with_gc2, shape.level_count, shape.sent_per_level(),
    ));
}

fn slots(lengths: &[u32]) -> Result<usize, ProtocolError> {
    if lengths.len() > MAX_LEVELS || lengths.first().copied().unwrap_or_default() == 0 {
        return Err(INVALID);
    }
    lengths.iter().try_fold(0usize, |n, &len| n.checked_add(len as usize).filter(|&sum| sum <= MAX_SLOTS).ok_or(INVALID))
}

#[derive(Default)]
struct Budget {
    pages: usize,
    bytes: usize,
}

impl Budget {
    fn charge(&mut self, len: usize) -> Result<(), ProtocolError> {
        if len > PAGE_BYTES || self.pages >= MAX_PAGES || len > MAX_BYTES - self.bytes {
            return Err(ProtocolError::Other("pruning proof transport budget exceeded"));
        }
        self.pages += 1;
        self.bytes += len;
        Ok(())
    }
}

/// Pins a single native proof across pulls without retaining encoded pages.
pub struct ProofSender {
    format: HeaderFormat,
    proof: Arc<PruningPointProof>,
    lengths: Vec<u32>,
    stream_id: u64,
    offset: usize,
    total: usize,
    level: usize,
    index: usize,
    budget: Budget,
}

impl ProofSender {
    pub fn new(format: HeaderFormat, proof: Arc<PruningPointProof>, stream_id: u64) -> Result<Self, ProtocolError> {
        if stream_id == 0 || proof.len() > MAX_LEVELS {
            return Err(INVALID);
        }
        let lengths = proof.iter().map(|l| u32::try_from(l.len()).map_err(|_| INVALID)).collect::<Result<Vec<_>, _>>()?;
        let total = slots(&lengths)?;
        Ok(Self { format, proof, lengths, stream_id, offset: 0, total, level: 0, index: 0, budget: Budget::default() })
    }

    pub fn pull(&mut self, request: RequestPruningPointProofMessage) -> Result<(PruningPointProofMessage, bool), ProtocolError> {
        if request.stream_id != self.stream_id || request.offset as usize != self.offset || self.offset == self.total {
            return Err(INVALID);
        }
        let mut page = PruningPointProofPage {
            stream_id: self.stream_id,
            offset: request.offset,
            level_lengths: self.lengths.clone(),
            headers: vec![],
        };
        // Reserve nested message framing; each embedded header has a one-byte
        // field key and at most ten bytes of length prefix.
        let mut remaining = PAGE_BYTES - page.encoded_len() - 16;
        while self.offset < self.total {
            while self.index == self.proof[self.level].len() {
                self.level += 1;
                self.index = 0;
            }
            let header = protowire::BlockHeader::from((self.format, self.proof[self.level][self.index].as_ref()));
            let cost = header.encoded_len() + 11;
            if cost > remaining {
                if page.headers.is_empty() {
                    return Err(ProtocolError::Other("single pruning header exceeds page budget"));
                }
                break;
            }
            remaining -= cost;
            page.headers.push(header);
            self.index += 1;
            self.offset += 1;
        }
        let msg = PruningPointProofMessage { headers: vec![], page: Some(page) };
        self.budget.charge(msg.encoded_len())?;
        Ok((msg, self.offset == self.total))
    }
}

/// One response per pull. Drop this receiver on error or expiry. Consensus
/// checks still run on the complete proof, never on a prefix.
pub struct ProofReceiver {
    format: HeaderFormat,
    stream_id: u64,
    lengths: Vec<u32>,
    offset: usize,
    level: usize,
    proof: PruningPointProof,
    cache: HashMap<BlockHash, Arc<Header>>,
    budget: Budget,
    done: bool,
}

impl ProofReceiver {
    pub fn new(format: HeaderFormat) -> Self {
        Self {
            format,
            stream_id: rand::random::<u64>().max(1),
            lengths: vec![],
            offset: 0,
            level: 0,
            proof: vec![],
            cache: HashMap::new(),
            budget: Budget::default(),
            done: false,
        }
    }

    pub fn request(&self) -> RequestPruningPointProofMessage {
        RequestPruningPointProofMessage { stream_id: self.stream_id, offset: self.offset as u32 }
    }

    pub fn feed(&mut self, msg: PruningPointProofMessage) -> Result<Option<PruningPointProof>, ProtocolError> {
        if self.done {
            return Err(INVALID);
        }
        self.done = true; // fail closed on any error
        if msg.page.is_none() {
            if self.offset != 0 {
                return Err(INVALID);
            }
            return Ok(Some(Versioned(self.format, msg).try_into()?));
        }
        self.budget.charge(msg.encoded_len())?;
        let page = msg.page.ok_or(INVALID)?;
        if !msg.headers.is_empty()
            || page.stream_id != self.stream_id
            || page.offset as usize != self.offset
            || page.headers.is_empty()
        {
            return Err(INVALID);
        }
        let total = slots(&page.level_lengths)?;
        if page.headers.len() > total.saturating_sub(self.offset) {
            return Err(INVALID);
        }
        if self.offset == 0 {
            self.lengths = page.level_lengths;
            self.proof.resize_with(self.lengths.len(), Vec::new);
        } else if page.level_lengths != self.lengths {
            return Err(INVALID);
        }
        for wire in page.headers {
            while self.proof[self.level].len() == self.lengths[self.level] as usize {
                self.level += 1;
            }
            let header: Header = Versioned(self.format, wire).try_into()?;
            self.proof[self.level].push(intern_header(&mut self.cache, header)?);
            self.offset += 1;
        }
        if self.offset == total {
            self.cache = HashMap::new();
            return Ok(Some(std::mem::take(&mut self.proof)));
        }
        self.done = false;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::genesis::{GENESIS, TESTNET_GENESIS};

    const FORMAT: HeaderFormat = HeaderFormat::Compressed;

    fn example() -> Arc<PruningPointProof> {
        let h = Arc::new(Header::from(&GENESIS));
        let other = Arc::new(Header::from(&TESTNET_GENESIS));
        Arc::new(vec![vec![h.clone(), other.clone()], vec![], vec![other, h], vec![]])
    }

    fn legacy(proof: &PruningPointProof) -> PruningPointProofMessage {
        PruningPointProofMessage { page: None, headers: proof.iter().map(|v| (FORMAT, v).into()).collect() }
    }

    #[test]
    fn legacy_size_check_matches_prost_including_empty_levels_and_response_id() {
        for proof in [Arc::new(vec![]), Arc::new(vec![vec![]]), example()] {
            for response_id in [0, 1, 127, 128, 16_384, 2_097_152, u32::MAX] {
                let msg = legacy_proof_response(FORMAT, &proof, response_id).unwrap();
                assert_eq!(msg, legacy(&proof));
                let wrapper = crate::make_response!(protowire::kaspad_message::Payload::PruningPointProof, msg, response_id);
                let bytes = wrapper.encoded_len();
                assert!(legacy_fits(FORMAT, &proof, response_id, bytes));
                assert!(!legacy_fits(FORMAT, &proof, response_id, bytes - 1));
                assert_eq!(ProofReceiver::new(FORMAT).feed(legacy(&proof)).unwrap().unwrap(), *proof);
            }
        }
    }

    #[test]
    fn t12_mixed_proof_send_shape_matches_wire_for_every_response_width() {
        use kaspa_consensus_core::pow_layer0::{POW_ALGO_ID_BLAKE2B_SHA3, POW_ALGO_ID_PALW_COMMITTED_V2};

        // wire29/mixed.json records 46 populated and 45 empty commitments.
        // Reproduce the aggregate payload size, not the historical header bodies.
        let mut levels = vec![vec![], vec![], vec![]];
        for i in 0..91 {
            let mut h = Header::from(&GENESIS);
            h.nonce = i as u64;
            if i % 2 == 0 {
                h.pow_algo_id = POW_ALGO_ID_PALW_COMMITTED_V2;
                h = h.with_palw_commitment(vec![0x5a; 363_262 / 46 + usize::from(i / 2 < 363_262 % 46)]);
            } else {
                h.pow_algo_id = POW_ALGO_ID_BLAKE2B_SHA3;
                h.finalize();
            }
            levels[if i < 32 { 0 } else { 2 }].push(Arc::new(h));
        }
        let proof = Arc::new(levels);
        let cases = [(0, 0), (1, 1), (127, 1), (128, 2), (16_384, 3), (2_097_152, 4), (u32::MAX, 5)];
        for format in [HeaderFormat::Legacy, HeaderFormat::Compressed] {
            let mut rx = ProofReceiver::new(format);
            let mut tx = ProofSender::new(format, proof.clone(), rx.request().stream_id).unwrap();
            let (paged, done) = tx.pull(rx.request()).unwrap();
            assert!(done);
            for (id, width) in cases {
                let legacy = legacy_proof_response(format, &proof, id).unwrap();
                for message in [legacy, paged.clone()] {
                    let shape = ProofSendShape::new(&message, id);
                    assert_eq!(shape.response_varint_bytes, width);
                    assert_eq!(shape.response_field_bytes, if id == 0 { 0 } else { width + 2 });
                    assert_eq!(shape.sent_per_level(), &[32, 0, 59]);
                    assert_eq!((shape.with_palw, shape.without_palw, shape.palw_bytes), (46, 45, 363_262));
                    let frame = crate::make_response!(protowire::kaspad_message::Payload::PruningPointProof, message, id);
                    let wire = frame.encode_to_vec();
                    assert_eq!(wire.len(), frame.encoded_len());
                    let mut decoded = protowire::KaspadMessage::decode(wire.as_slice()).unwrap();
                    assert_eq!(decoded.response_id, id);
                    decoded.response_id = 0;
                    assert_eq!(wire.len() - decoded.encoded_len(), shape.response_field_bytes);
                    let Some(protowire::kaspad_message::Payload::PruningPointProof(body)) = decoded.payload else {
                        panic!("wrong proof payload");
                    };
                    if body.page.is_none() {
                        assert!(legacy_fits(format, &proof, id, wire.len()));
                        assert!(!legacy_fits(format, &proof, id, wire.len() - 1));
                        assert_eq!(ProofReceiver::new(format).feed(body).unwrap().unwrap(), *proof);
                    }
                }
            }
            assert_eq!(rx.feed(paged).unwrap().unwrap(), *proof);
        }
    }

    #[test]
    fn legacy_and_paged_proofs_refuse_conflicting_fields_on_a_repeated_hash() {
        let proof = example();
        let mut old = legacy(&proof);
        // The genesis header predates the EVM hash fields.
        let altered = &mut old.headers[2].headers[1];
        altered.evm_payload_hash = Some(BlockHash::from_u64_word(7).into());
        let decoded = Header::try_from(Versioned(FORMAT, altered.clone())).unwrap();
        assert_eq!(decoded.hash, proof[0][0].hash);
        assert_ne!(decoded, *proof[0][0]);
        assert!(ProofReceiver::new(FORMAT).feed(old.clone()).is_err());

        let mut rx = ProofReceiver::new(FORMAT);
        let mut tx = ProofSender::new(FORMAT, proof, rx.request().stream_id).unwrap();
        let (mut msg, _) = tx.pull(rx.request()).unwrap();
        msg.page.as_mut().unwrap().headers[3] = old.headers[2].headers[1].clone();
        assert!(rx.feed(msg).is_err());
    }

    #[test]
    fn proof_pages_round_trip_across_levels_and_preserve_legacy_order() {
        let mut proof = example();
        let level = &mut Arc::make_mut(&mut proof)[0];
        level.resize(24_000, level[0].clone());
        let mut rx = ProofReceiver::new(FORMAT);
        let mut tx = ProofSender::new(FORMAT, proof.clone(), rx.request().stream_id).unwrap();
        let first_request = rx.request();
        let (first, done) = tx.pull(rx.request()).unwrap();
        assert!(!done && first.encoded_len() <= PAGE_BYTES);
        let first_count = first.page.as_ref().unwrap().headers.len();
        assert_eq!(ProofSendShape::new(&first, 0).sent_per_level(), &[first_count, 0, 0, 0]);
        assert!(tx.pull(first_request).is_err());
        assert!(rx.feed(first).unwrap().is_none());
        let received = loop {
            let (page, done) = tx.pull(rx.request()).unwrap();
            assert!(page.encoded_len() <= PAGE_BYTES);
            if done {
                let count = page.page.as_ref().unwrap().headers.len();
                assert_eq!(ProofSendShape::new(&page, 0).sent_per_level(), &[count.saturating_sub(2), 0, count.min(2), 0]);
            }
            let decoded = PruningPointProofMessage::decode(page.encode_to_vec().as_slice()).unwrap();
            let result = rx.feed(decoded).unwrap();
            assert_eq!(done, result.is_some());
            if let Some(result) = result {
                break result;
            }
        };
        assert_eq!(received, *proof);
        assert!(Arc::ptr_eq(&received[0][0], &received[2][1]));
        assert!(rx.feed(legacy(&example())).is_err());
    }

    #[test]
    fn proof_legacy_request_and_single_response_remain_compatible() {
        assert!(RequestPruningPointProofMessage::default().encode_to_vec().is_empty());
        let proof = example();
        let mut rx = ProofReceiver::new(FORMAT);
        assert_ne!(rx.request().stream_id, 0);
        assert_eq!(rx.feed(legacy(&proof)).unwrap().unwrap(), *proof);
    }

    #[test]
    fn proof_pages_reject_gaps_replays_changed_shape_and_legacy_splicing() {
        for case in 0..8 {
            let mut rx = ProofReceiver::new(FORMAT);
            let mut tx = ProofSender::new(FORMAT, example(), rx.request().stream_id).unwrap();
            let (mut first, _) = tx.pull(rx.request()).unwrap();
            assert!(PruningPointProof::try_from(Versioned(FORMAT, first.clone())).is_err());
            let mut next = first.clone();
            let page = next.page.as_mut().unwrap();
            page.headers = first.page.as_mut().unwrap().headers.split_off(1);
            page.offset = 1;
            assert!(rx.feed(first.clone()).unwrap().is_none());
            match case {
                0 => next = first,
                1 => page.offset += 1,
                2 => page.stream_id ^= 1,
                3 => page.level_lengths.swap(1, 2),
                4 => page.headers.clear(),
                5 => next = legacy(&example()),
                6 => next.headers = legacy(&example()).headers,
                _ => page.headers.push(page.headers[0].clone()),
            }
            assert!(rx.feed(next).is_err());
        }
    }

    #[test]
    fn proof_transport_caps_are_checked_before_assembly() {
        assert!(slots(&[]).is_err());
        assert!(slots(&[0, 1]).is_err());
        assert!(slots(&[1; MAX_LEVELS + 1]).is_err());
        assert!(slots(&[1, u32::MAX]).is_err());
        assert!(Budget::default().charge(PAGE_BYTES + 1).is_err());
        assert!(Budget { pages: MAX_PAGES, bytes: 1 }.charge(1).is_err());
        assert!(Budget { pages: 1, bytes: MAX_BYTES }.charge(1).is_err());
    }
}
