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
            for response_id in [0, 127, 128, u32::MAX] {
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
        assert!(tx.pull(first_request).is_err());
        assert!(rx.feed(first).unwrap().is_none());
        let received = loop {
            let (page, done) = tx.pull(rx.request()).unwrap();
            assert!(page.encoded_len() <= PAGE_BYTES);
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
