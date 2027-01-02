//! Self-contained lane evidence for a local Court contract. Original headers
//! and certified decoder fields already have one immutable selected binding.
//! Each subsequent tail keeps its literal prefix and interns complete 64-byte
//! words starting from the end, where Merkle siblings are naturally aligned.
use super::*;
pub(crate) const TAG: &[u8; 8] = b"PALWHCW2";
const LITERAL: u16 = u16::MAX;
const CHUNK: usize = 64;
const TILE: u16 = 1 << 15;

fn headers(counts: &[u64; 4], roots: &[Hash64; 4]) -> Vec<u8> {
    let mut result = Vec::with_capacity(4 * 72);
    for (count, root) in counts.iter().zip(roots) {
        result.extend(count.to_le_bytes());
        result.extend(root.as_byte_slice());
    }
    result
}

fn encode_tail<'a>(
    wire: &mut Vec<u8>,
    words: &mut BTreeMap<&'a [u8; CHUNK], u16>,
    tail: &'a [u8],
    tile: bool,
) -> Result<bool, String> {
    let len = u16::try_from(tail.len()).map_err(|_| "oversized direct opening")?;
    if len >= TILE {
        return Err("oversized packed operand".into());
    }
    wire.extend((if tile { len | TILE } else { len }).to_le_bytes());
    let (prefix, chunks) = tail.split_at(tail.len() % CHUNK);
    wire.extend(prefix);
    for bytes in chunks.chunks_exact(CHUNK) {
        let chunk: &[u8; CHUNK] = bytes.try_into().expect("a full word");
        let next = words.len();
        match words.entry(chunk) {
            Entry::Occupied(entry) => wire.extend(entry.get().to_le_bytes()),
            Entry::Vacant(entry) => {
                if next >= usize::from(LITERAL) {
                    return Ok(false);
                }
                entry.insert(next as u16);
                wire.extend(LITERAL.to_le_bytes());
                wire.extend(chunk);
            }
        }
        if wire.len() > MAX_FILING_BYTES {
            return Ok(false);
        }
    }
    Ok(wire.len() <= MAX_FILING_BYTES)
}

pub(crate) fn pack(
    work: &crate::palw_tb1::qf1_terminal_carrier::HistoryWork,
    program: &[u8],
    mut wire: &[u8],
) -> Result<Option<Vec<u8>>, String> {
    let original_len = wire.len();
    if original_len > MAX_LOCAL_FILING_BYTES || take(&mut wire, 8)? != b"PALWHCW1" {
        return Err("invalid local witness".into());
    }
    let mut out = TAG.to_vec();
    out.extend(take(&mut wire, 12)?);
    let mut params = read_field(&mut wire)?;
    if params.len() > MAX_COURT_BYTES
        || take(&mut params, 8)? != b"PALWHIS1"
        || read_field(&mut params)? != work.decoder.spec.encode().as_slice()
        || read_field(&mut params)? != work.frame.as_slice()
        || read_field(&mut params)? != program
    {
        return Err("direct witness differs from certified program".into());
    }
    if params.len() + out.len() + 4 > MAX_FILING_BYTES {
        return Ok(None);
    }
    out.extend((params.len() as u32).to_le_bytes());
    out.extend(params);
    let head = headers(&work.counts, &work.roots);
    let mut words = BTreeMap::new();
    let mut fields = 0;
    while !wire.is_empty() {
        fields += 1;
        let field = read_field(&mut wire)?;
        if fields > MAX_TILES + 1 || field.len() > crate::palw_qf1::hex64_tiles::MAX_TICKET_TILE_BYTES {
            return Err("excessive direct openings".into());
        }
        let tile_body = field.strip_prefix(b"PALWTOP1");
        let body = tile_body.unwrap_or(field);
        let tail = body.strip_prefix(head.as_slice()).ok_or("direct opening differs from Original")?;
        if !encode_tail(&mut out, &mut words, tail, tile_body.is_some())? {
            return Ok(None);
        }
    }
    Ok((out.len() < original_len).then_some(out))
}

#[derive(Default)]
struct Words<'a> {
    values: Vec<&'a [u8; CHUNK]>,
    seen: BTreeSet<&'a [u8; CHUNK]>,
}

impl<'a> Words<'a> {
    fn read_tail(&mut self, wire: &mut &'a [u8], prefix: &[u8], head: &[u8]) -> Result<Vec<u8>, String> {
        let encoded = u16::from_le_bytes(take(wire, 2)?.try_into().expect("two bytes"));
        if (encoded & TILE != 0) == prefix.is_empty() {
            return Err("unexpected packed operand kind".into());
        }
        let len = usize::from(encoded & !TILE);
        if prefix.len() + head.len() + len > crate::palw_qf1::hex64_tiles::MAX_TICKET_TILE_BYTES {
            return Err("oversized packed operand".into());
        }
        let mut result = Vec::with_capacity(prefix.len() + head.len() + len);
        result.extend(prefix);
        result.extend(head);
        result.extend(take(wire, len % CHUNK)?);
        for _ in 0..len / CHUNK {
            let id = u16::from_le_bytes(take(wire, 2)?.try_into().expect("two bytes"));
            let value = if id == LITERAL {
                let value: &[u8; CHUNK] = take(wire, CHUNK)?.try_into().expect("one complete word");
                if !self.seen.insert(value) {
                    return Err("duplicate packed literal".into());
                }
                self.values.push(value);
                value
            } else {
                *self.values.get(usize::from(id)).ok_or("unknown packed word")?
            };
            result.extend(value);
        }
        Ok(result)
    }
}

pub(super) fn judge(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    registration: &crate::palw_tb1::exec_registration::ExecRegistration<'_>,
    class: &crate::palw_tir_admission_v1::PalwTirClassRecordV1,
    selected: SelectedParts<'_>,
    mut wire: &[u8],
) -> Result<bool, HistoryFailure> {
    if registration.split_filing_policy.is_none() || wire.len() > MAX_FILING_BYTES || take(&mut wire, 8)? != TAG {
        return Err("packed lane evidence requires local Court terms".into());
    }
    let q = Request {
        spec: *spec,
        attempt: *attempt,
        ticket: *ticket,
        position: word(&mut wire)?,
        layer: u16::from_le_bytes(super::super::hex64_terminal::array(&mut wire)?),
        node: u16::from_le_bytes(super::super::hex64_terminal::array(&mut wire)?),
        lane: word(&mut wire)?,
    };
    let (decoder, frame) = super::super::hex64_input::certified_decoder(selected.close, Hash64::from_bytes(*spec), registration)?;
    let tail = read_field(&mut wire)?;
    let mut params = b"PALWHIS1".to_vec();
    let base = decoder.spec.encode();
    for field in [base.as_slice(), frame, class.program.as_slice()] {
        if field.len().checked_add(4).is_none_or(|len| len > MAX_COURT_BYTES - params.len()) {
            return Err("certified parameter stream exceeds Court bound".into());
        }
        params.extend((field.len() as u32).to_le_bytes());
        params.extend(field);
    }
    if tail.len() > MAX_COURT_BYTES - params.len() {
        return Err("packed parameter disclosure exceeds Court bound".into());
    }
    params.extend(tail);
    let head = headers(&selected.counts, &selected.roots);
    let mut words = Words::default();
    let mut fields = 0;
    let (computed, recorded) = check_native_v1(&params, &q, &mut |_, tile| {
        fields += 1;
        if fields > MAX_TILES + 1 {
            return Err("excessive packed openings".into());
        }
        let prefix = if tile == TOKEN_OPERAND { &[][..] } else { b"PALWTOP1".as_slice() };
        words.read_tail(&mut wire, prefix, &head)
    })?;
    if !wire.is_empty() {
        return Err("trailing packed history opening".into());
    }
    Ok(computed != recorded)
}

// Use the selected work headers for both the direct decoder and the
// independent paid transport. Returning the uncompressed operands lets
// the Court regression replay exactly the bytes which failed to fit.
#[cfg(test)]
pub(crate) fn append_maximum_test_operands(raw: &mut Vec<u8>, head: &[u8]) {
    use crate::palw_qf1::hex64_tiles::MAX_TICKET_TILE_BYTES;
    let prefix = b"PALWTOP1";
    let max = MAX_TICKET_TILE_BYTES - head.len() - prefix.len();
    let mut packed = Vec::new();
    let repeated = vec![23; max];
    assert!(encode_tail(&mut packed, &mut BTreeMap::new(), &repeated, true).unwrap());
    assert!(packed.len() < max);
    let mut bytes = packed.as_slice();
    let expanded = Words::default().read_tail(&mut bytes, prefix, head).unwrap();
    assert_eq!(expanded.len(), MAX_TICKET_TILE_BYTES);
    assert_eq!(&expanded[prefix.len()..prefix.len() + head.len()], head);
    assert!(bytes.is_empty());
    packed[..2].copy_from_slice(&(TILE | (max + 1) as u16).to_le_bytes());
    assert_eq!(Words::default().read_tail(&mut packed.as_slice(), prefix, head).unwrap_err(), "oversized packed operand");

    // No duplicate complete words in the final, variable part of each
    // operand. A direct encoding must decline without truncating.
    let start = raw.len();
    for i in 0..=MAX_TILES {
        raw.extend((MAX_TICKET_TILE_BYTES as u32).to_le_bytes());
        raw.extend(prefix);
        raw.extend(head);
        let offset = raw.len();
        raw.resize(offset + max, 0);
        for (j, word) in raw[offset..].rchunks_exact_mut(CHUNK).enumerate() {
            word[..8].copy_from_slice(&((i * max + j) as u64).to_le_bytes());
        }
    }
    let mut words = BTreeMap::new();
    let mut wire = TAG.to_vec();
    let tails = raw[start..].chunks_exact(4 + MAX_TICKET_TILE_BYTES);
    assert_eq!(tails.len(), MAX_TILES + 1);
    assert!(tails.into_iter().any(|field| {
        !encode_tail(&mut wire, &mut words, &field[4 + prefix.len() + head.len()..], true).unwrap()
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maximum_packed_operand_checks_expanded_size_and_incompressible_tails() {
        append_maximum_test_operands(&mut Vec::new(), &headers(&[1; 4], &[Hash64::default(); 4]));
    }

    #[test]
    fn shared_siblings_round_trip_with_a_literal_prefix_and_backward_references() {
        let part = [&[1, 2, 3][..], &[7; 64], &[8; 64], &[7; 64]].concat();
        let mut wire = Vec::new();
        let mut words = BTreeMap::new();
        assert!(encode_tail(&mut wire, &mut words, &part, false).unwrap());
        assert!(encode_tail(&mut wire, &mut words, &part, false).unwrap());
        assert_eq!(wire.len(), (2 + 3 + 66 + 66 + 2) + (2 + 3 + 2 + 2 + 2));
        let mut reader = Words::default();
        let mut bytes = wire.as_slice();
        assert_eq!(reader.read_tail(&mut bytes, &[], &[]).unwrap(), part);
        assert_eq!(reader.read_tail(&mut bytes, &[], &[]).unwrap(), part);
        assert!(bytes.is_empty());
        assert!(Words::default().read_tail(&mut &[64, 0, 0, 0][..], &[], &[]).is_err());
        let repeated = [&[128, 0, 255, 255][..], &[7; 64], &[255, 255], &[7; 64]].concat();
        assert!(Words::default().read_tail(&mut &repeated[..], &[], &[]).is_err());
    }
}
