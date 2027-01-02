//! Ticket-bound terminal openings for the HEX64 decoder. Callers pin the descriptor, attempt and ticket.
use crate::Hash64;

pub fn hash(key: &[u8], parts: &[&[u8]]) -> Hash64 {
    let mut h = blake2b_simd::Params::new().key(key).to_state();
    for v in parts {
        h.update(v);
    }
    Hash64::from_bytes(*h.finalize().as_array())
}

/// Reconstruct the local HEX64 Ticket from the ordered Input, Answer, Readout and Trace commitments.
/// The caller supplies the pinned decoder and attempt. The digest binds the supplied commitments;
/// opening checks and assigned target evaluation are separate operations.
pub fn hex64_work_ticket(spec: &[u8; 64], attempt: &[u8; 32], counts: &[u64; 4], roots: &[Hash64; 4]) -> Result<[u8; 32], String> {
    if counts.contains(&0) || counts[0].checked_add(counts[1]) != Some(counts[3]) {
        return Err("invalid decoder work counts".into());
    }
    let mut h = blake2b_simd::Params::new().hash_length(32).key(b"MISAKA/PALW/TIR/hex64-work/ticket/v1").to_state();
    h.update(spec).update(attempt);
    for (count, root) in counts.iter().zip(roots) {
        h.update(&count.to_le_bytes()).update(&root.as_bytes());
    }
    Ok(h.finalize().as_bytes().try_into().expect("32-byte work ticket"))
}

pub fn take<'b>(input: &mut &'b [u8], n: usize) -> Result<&'b [u8], String> {
    let (v, rest) = input.split_at_checked(n).ok_or("truncated ticket opening")?;
    *input = rest;
    Ok(v)
}
pub fn array<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], String> {
    Ok(take(input, N)?.try_into().expect("exact length"))
}

pub fn headers(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    ticket: &[u8; 32],
    witness: &mut &[u8],
) -> Result<([u64; 4], [Hash64; 4]), String> {
    let mut counts = [0u64; 4];
    let mut roots = [Hash64::from_bytes([0; 64]); 4];
    for (n, root) in counts.iter_mut().zip(&mut roots) {
        *n = u64::from_le_bytes(array(witness)?);
        *root = Hash64::from_bytes(array(witness)?);
    }
    if hex64_work_ticket(spec, attempt, &counts, &roots).as_ref() != Ok(ticket) {
        return Err("work headers differ from fixed ticket or decoder geometry".into());
    }
    Ok((counts, roots))
}

pub fn path_top(mut at: u64, mut width: u64, mut node: Hash64, witness: &mut &[u8]) -> Result<Hash64, String> {
    use crate::palw_artifact::artifact_node_v1;
    while width > 1 {
        if (at ^ 1) < width {
            let sibling = Hash64::from_bytes(array(witness)?);
            node = if at.is_multiple_of(2) { artifact_node_v1(&node, &sibling) } else { artifact_node_v1(&sibling, &node) };
        }
        at /= 2;
        width = width.div_ceil(2);
    }
    Ok(node)
}

pub const MAX_READOUT_OPENING_BYTES: usize = 1 << 20;

pub fn read_descriptor(spec: &[u8; 64], row: &mut &[u8]) -> Result<super::decoder_spec::DecoderSpec, String> {
    let base_len = u32::from_le_bytes(array(row)?) as usize;
    let frame_len = u32::from_le_bytes(array(row)?) as usize;
    super::decoder_spec::DecoderSpec::from_hex64_preimages(spec, take(row, base_len)?, take(row, frame_len)?)
}

pub enum TerminalOutcome {
    Matches { eos: bool, answer_len: u32, last: u32 },
    Mismatch(&'static str),
}

pub(crate) fn verify_work_leaf(
    spec: &[u8; 64],
    attempt: &[u8; 32],
    kind: u8,
    count: u64,
    index: u64,
    bytes: &[u8],
    root: Hash64,
    path: &mut &[u8],
) -> Result<(), String> {
    if index >= count {
        return Err("work leaf outside committed tree".into());
    }
    let leaf = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[kind], &index.to_le_bytes(), bytes]);
    let top = path_top(index, count, leaf, path)?;
    if hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[spec, attempt, &[kind], &count.to_le_bytes(), &top.as_bytes()]) != root {
        return Err("work leaf differs from ticket root".into());
    }
    Ok(())
}

/// Check whether generation continued past an authenticated EOS in Answer.
pub fn check_ticket_interior_eos(spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32], mut data: &[u8]) -> Result<bool, String> {
    if data.len() > MAX_READOUT_OPENING_BYTES || take(&mut data, 8)? != b"PALWEOS1" {
        return Err("invalid interior answer opening".into());
    }
    let (counts, roots) = headers(spec, attempt, ticket, &mut data)?;
    let desc = read_descriptor(spec, &mut data)?;
    let index = u64::from(u32::from_le_bytes(array(&mut data)?));
    if index + 1 >= counts[1] {
        return Err("expected a non-final answer position".into());
    }
    let token = array::<4>(&mut data)?;
    verify_work_leaf(spec, attempt, 2, counts[1], index, &token, roots[1], &mut data)?;
    if !data.is_empty() {
        return Err("trailing interior answer opening".into());
    }
    Ok(desc.eos == Some(u32::from_le_bytes(token)))
}

/// Open the last answer and the terminal Trace record. Earlier answer tokens are outside this local check.
pub fn check_ticket_end(spec: &[u8; 64], attempt: &[u8; 32], ticket: &[u8; 32], mut data: &[u8]) -> Result<TerminalOutcome, String> {
    if data.len() > MAX_READOUT_OPENING_BYTES || take(&mut data, 8)? != b"PALWEND1" {
        return Err("invalid end opening".into());
    }
    let (counts, roots) = headers(spec, attempt, ticket, &mut data)?;
    let desc = read_descriptor(spec, &mut data)?;
    let token = array::<4>(&mut data)?;
    let last = u32::from_le_bytes(token);
    let mut end = take(&mut data, 2 + 4 * 4 + 3 * 64)?;
    verify_work_leaf(spec, attempt, 2, counts[1], counts[1] - 1, &token, roots[1], &mut data)?;
    verify_work_leaf(spec, attempt, 4, counts[3], counts[3] - 1, end, roots[3], &mut data)?;
    if !data.is_empty() {
        return Err("trailing end opening".into());
    }
    let [tag, stopped] = array(&mut end)?;
    let positions = u32::from_le_bytes(array(&mut end)?);
    let answer_len = u32::from_le_bytes(array(&mut end)?);
    let limit = u32::from_le_bytes(array(&mut end)?);
    let terminal_token = u32::from_le_bytes(array(&mut end)?);
    let eos = desc.eos == Some(last);
    let bad = if tag != 2 {
        Some("record type")
    } else if u64::from(positions) != counts[3] - 1 || u64::from(answer_len) != counts[1] {
        Some("execution length")
    } else if limit != desc.max_new_tokens || answer_len > limit {
        Some("generation limit")
    } else if terminal_token != last {
        Some("last answer token")
    } else if stopped != u8::from(eos) || (!eos && answer_len != limit) {
        Some("stop reason")
    } else if desc.width == 0 || u64::from(answer_len) * u64::from(desc.width.div_ceil(64)) != counts[2] {
        Some("Readout count")
    } else if roots[..3].iter().zip(end.chunks_exact(64)).any(|(root, bytes)| root.as_bytes() != bytes) {
        Some("terminal roots")
    } else {
        None
    };
    Ok(match bad {
        Some(reason) => TerminalOutcome::Mismatch(reason),
        None => TerminalOutcome::Matches { eos, answer_len, last },
    })
}

#[cfg(test)]
mod trace_opening_tests {
    use super::*;

    #[test]
    fn odd_terminal_leaf_uses_one_sibling_and_the_registered_descriptor() {
        use crate::palw_artifact::artifact_node_v1;
        let spec = [3; 64];
        let attempt = [5; 32];
        let record = b"terminal";
        let count = 3u64;
        let index = 2u64;
        let leaf = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[4], &index.to_le_bytes(), record]);
        let left = Hash64::from_bytes([7; 64]);
        let top = artifact_node_v1(&left, &leaf);
        let root = hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[&spec, &attempt, &[4], &count.to_le_bytes(), &top.as_bytes()]);
        let proof = left.as_bytes();
        let mut path = proof.as_slice();
        verify_work_leaf(&spec, &attempt, 4, count, index, record, root, &mut path).unwrap();
        assert!(path.is_empty());
        assert!(verify_work_leaf(&[9; 64], &attempt, 4, count, index, record, root, &mut proof.as_slice()).is_err());
        assert!(verify_work_leaf(&spec, &attempt, 4, count, count, record, root, &mut proof.as_slice()).is_err());
    }
}
