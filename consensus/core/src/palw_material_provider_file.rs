//! Optional local file layout. All signed and native bytes remain canonical.
use super::{NativeRetainedV1, PalwMaterialCapacityErrorV1 as E, Store, reserve_native_requests_v1};
const MAGIC: &[u8; 8] = b"\xff\xff\xff\xffMRF1";
const HEADER: usize = 20;
const RECORD: usize = 24;
const MAX: usize = 4096;
const MIN: usize = 64;
type Span = (usize, usize, usize); // destination, length, earlier source

impl NativeRetainedV1<Store> {
    /// Optional compaction falls back to the fully reserved raw snapshot.
    pub fn shared_provider_file_v1(&self, raw: &[u8]) -> Option<NativeRetainedV1<Vec<u8>>> {
        let n = self.contracts.values().try_fold(0usize, |n, (_, _, data)| n.checked_add(data.len()))?;
        if !(2..=MAX).contains(&n) {
            return None;
        }
        let _index = reserve_native_requests_v1((n * std::mem::size_of::<Span>()) as u64).ok()?;
        let mut spans = Vec::new();
        spans.try_reserve_exact(n).ok()?;
        // Borsh map length, consent, manifest ID, manifest, data count,
        // claim and byte count. Verify each actual range before sharing it.
        let mut at = 4usize;
        for (_, manifest, data) in self.contracts.values() {
            at = at.checked_add(64 + 64 + 4)?.checked_add(borsh::object_length(manifest).ok()?)?;
            for body in data.values() {
                at = at.checked_add(64 + 4)?;
                let end = at.checked_add(body.len())?;
                if raw.get(at..end)? != body.as_slice() {
                    return None;
                }
                if body.len() >= 64 + MIN {
                    spans.push((at + 64, body.len() - 64, 0));
                }
                at = end;
            }
        }
        if at != raw.len() {
            return None;
        }
        pack(raw, &mut spans)
    }
}
fn pack(raw: &[u8], spans: &mut Vec<Span>) -> Option<NativeRetainedV1<Vec<u8>>> {
    let bytes = |start: usize, len: usize| &raw[start..start + len];
    spans.sort_unstable_by(|&(a, n, _), &(b, m, _)| bytes(a, n).cmp(bytes(b, m)).then(a.cmp(&b)));
    let mut previous = None;
    spans.retain_mut(|(dst, len, source)| {
        if let Some((start, n)) = previous
            && bytes(start, n) == bytes(*dst, *len)
        {
            *source = start;
            true
        } else {
            previous = Some((*dst, *len));
            false
        }
    });
    spans.sort_unstable_by_key(|s| s.0);
    let removed = spans.iter().try_fold(0usize, |sum, s| sum.checked_add(s.1))?;
    let size = raw.len().checked_sub(removed)?.checked_add(HEADER + RECORD * spans.len())?;
    if size >= raw.len() {
        return None;
    }
    let lease = reserve_native_requests_v1(size.try_into().ok()?).ok()?;
    let mut out = Vec::new();
    out.try_reserve_exact(size).ok()?;
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(raw.len() as u64).to_le_bytes());
    out.extend_from_slice(&(spans.len() as u32).to_le_bytes());
    let mut at = 0;
    for &(dst, len, source) in spans.iter() {
        for word in [dst, len, source] {
            out.extend_from_slice(&(word as u64).to_le_bytes());
        }
        out.extend_from_slice(raw.get(at..dst)?);
        at = dst.checked_add(len)?;
    }
    out.extend_from_slice(raw.get(at..)?);
    (out.len() == size).then(|| NativeRetainedV1::from_owner_reserved_v1(out, lease))
}

fn word<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], E> {
    let (bytes, tail) = input.split_at_checked(N).ok_or(E::Incomplete)?;
    *input = tail;
    bytes.try_into().map_err(|_| E::Incomplete)
}
pub(super) fn expand(raw: &[u8], cap: u64) -> Result<Option<NativeRetainedV1<Vec<u8>>>, E> {
    if raw.len() as u64 > cap {
        return Err(E::Capacity);
    }
    let Some(mut input) = raw.strip_prefix(MAGIC) else { return Ok(None) };
    let size = u64::from_le_bytes(word(&mut input)?);
    let count = u32::from_le_bytes(word(&mut input)?) as usize;
    if size > cap || size <= raw.len() as u64 || !(1..=MAX).contains(&count) || count > input.len() / RECORD {
        return Err(E::Capacity);
    }
    let lease = reserve_native_requests_v1(size).map_err(E::LocalResource)?;
    let size = usize::try_from(size).map_err(|_| E::Capacity)?;
    let mut out = Vec::new();
    out.try_reserve_exact(size).map_err(|_| E::LocalRawMaterialCapacity)?;
    let read = |data: &mut &[u8]| usize::try_from(u64::from_le_bytes(word(data)?)).map_err(|_| E::Capacity);
    for _ in 0..count {
        let dst = read(&mut input)?;
        let len = read(&mut input)?;
        let source = read(&mut input)?;
        let end = source.checked_add(len).ok_or(E::Capacity)?;
        if len < MIN || end > dst || dst.checked_add(len).is_none_or(|n| n > size) {
            return Err(E::Substitution);
        }
        let gap = dst.checked_sub(out.len()).ok_or(E::Substitution)?;
        let (literal, tail) = input.split_at_checked(gap).ok_or(E::Incomplete)?;
        input = tail;
        out.extend_from_slice(literal);
        out.extend_from_within(source..end);
    }
    if input.len() != size - out.len() {
        return Err(E::Incomplete);
    }
    out.extend_from_slice(input);
    Ok(Some(NativeRetainedV1::from_owner_reserved_v1(out, lease)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_bytes_roundtrip_exactly_and_do_not_relax_cold_capacity() {
        let mut raw = vec![8; 1024];
        raw[0..4].copy_from_slice(&2u32.to_le_bytes());
        let mut spans = vec![(16, 256, 0), (304, 256, 0), (608, 256, 0)];
        let compact = pack(&raw, &mut spans).unwrap();
        assert!(compact.len() < raw.len());
        assert!(expand(&raw, 1024).unwrap().is_none());
        assert_eq!(expand(&compact, 1024).unwrap().unwrap().as_slice(), raw.as_slice());
        assert!(expand(&compact, 1023).is_err());
        for n in MAGIC.len()..compact.len() {
            assert!(expand(&compact[..n], 1024).is_err());
        }
        let mut changed = compact.to_vec();
        changed[HEADER + 16..HEADER + 24].copy_from_slice(&304u64.to_le_bytes());
        assert!(expand(&changed, 1024).is_err());
        let mut trailing = compact.to_vec();
        trailing.push(0);
        assert!(expand(&trailing, 1024).is_err());
        raw[304] = 1;
        raw[608] = 2;
        assert!(pack(&raw, &mut vec![(16, 256, 0), (304, 256, 0), (608, 256, 0)]).is_none());
    }
}
