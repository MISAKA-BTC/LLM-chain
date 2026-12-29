//! RFC-0001 §11.7.2. A reviewed layout must have its own magic and
//! signing domain. No existing signature covers the new fields.
use super::{falcon512::Schedule, take};
use kaspa_hashes::Hash64;

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub magic: &'static [u8; 8],
    pub domain: &'static [u8],
    pub schedule: Schedule,
    pub chain: u64,
    pub from_daa: u64,
}

// No public or isolated signing layout has been pinned. Do not derive
// identifiers from a network name or from untrusted envelope bytes.
const REVIEWED: &[Format] = &[];

impl Format {
    fn valid(self) -> bool {
        self.magic != super::MAGIC
            && self.magic != super::falcon512::MAGIC
            && self.magic != &[0; 8]
            && self.magic != super::falcon512::BIND
            && !self.domain.is_empty()
            && !self.domain.contains(&0)
            && self.domain.len() <= 64
            && self.domain != super::DOMAIN
            && self.domain != super::falcon512::SPEND
            && self.domain != super::falcon512::MANAGE
            && self.domain != super::falcon512::POP
            && self.schedule.valid(0)
            && self.from_daa >= self.schedule.spend_from
            && self.from_daa != u64::MAX
    }
}

fn find(rows: &[Format], genesis: Hash64, chain: u64) -> Option<Format> {
    let mut matched = rows.iter().filter(|f| f.chain == chain && f.schedule.genesis == genesis);
    let f = *matched.next()?;
    (matched.next().is_none() && f.valid()).then_some(f)
}

pub(super) fn for_call(schedule: Schedule, chain: u64, daa: u64) -> Option<Format> {
    let f = find(REVIEWED, schedule.genesis, chain)?;
    (f.schedule == schedule && daa >= f.from_daa).then_some(f)
}

pub(super) fn header(raw: &[u8]) -> Option<Format> {
    if REVIEWED.is_empty() {
        return None;
    }
    read_header(REVIEWED, raw)
}

fn read_header(rows: &[Format], mut b: &[u8]) -> Option<Format> {
    let magic = take::<8>(&mut b)?;
    let genesis = Hash64::from_bytes(*take(&mut b)?);
    let chain = u64::from_be_bytes(*take(&mut b)?);
    let f = find(rows, genesis, chain)?;
    (magic == f.magic
        && u64::from_be_bytes(*take(&mut b)?) == f.schedule.generation
        && u32::from_be_bytes(*take(&mut b)?) == f.schedule.suite)
        .then_some(f)
}

/// The consensus release must independently bind the whole network,
/// Genesis, parameters and activation point to the same reviewed format.
pub fn matches_schedule(schedule: Schedule, chain: u64, from_daa: u64) -> bool {
    for_call(schedule, chain, from_daa).is_some_and(|f| f.from_daa == from_daa)
}

pub fn boundary(genesis: Hash64, chain: u64) -> Option<u64> {
    find(REVIEWED, genesis, chain).map(|f| f.from_daa)
}

pub const TX: [u64; 3] = [32, 131072, 128];
pub const F003_CALLS: u64 = 8;

/// Two little-endian triples, in the order total internal allowance,
/// F003 suballocation. Both are inside the signed body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget([u8; 48]);
impl Budget {
    pub fn new(dynamic: [u64; 3], f003: [u64; 3]) -> Option<Self> {
        let mut raw = [0u8; 48];
        for (dst, value) in raw.chunks_exact_mut(8).zip(dynamic.into_iter().chain(f003)) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
        Self::read(raw)
    }
    pub(super) fn read(raw: [u8; 48]) -> Option<Self> {
        let field = |i: usize| u64::from_le_bytes(raw[i * 8..i * 8 + 8].try_into().expect("fixed width"));
        // One Falcon signature. Reject even a static+declared overflow
        // before consulting the signature cache or constructing calldata.
        for (i, cost) in [1, 897 + 666, 1].into_iter().enumerate() {
            if field(i).checked_add(cost)? > TX[i] || field(i + 3) > field(i) {
                return None;
            }
        }
        (field(3) <= F003_CALLS).then_some(Self(raw))
    }
    pub fn as_bytes(&self) -> &[u8; 48] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metered_header_needs_one_matching_review_and_separate_domain() {
        let genesis = Hash64::from_bytes([9; 64]);
        let schedule = Schedule { genesis, generation: 1, suite: 2, register_from: 4, spend_from: 5 };
        let f = Format { magic: b"TESTONLY", domain: b"test/unsigned", schedule, chain: 7, from_daa: 6 };
        let mut raw = f.magic.to_vec();
        raw.extend(genesis.as_bytes());
        raw.extend(f.chain.to_be_bytes());
        raw.extend(schedule.generation.to_be_bytes());
        raw.extend(schedule.suite.to_be_bytes());
        assert!(header(&raw).is_none());
        assert_eq!(read_header(&[f], &raw).unwrap().schedule, schedule);
        assert!(read_header(&[f, f], &raw).is_none());
        for bad in [
            Format { magic: super::super::falcon512::MAGIC, ..f },
            Format { domain: super::super::falcon512::SPEND, ..f },
            Format { chain: 8, ..f },
            Format { from_daa: 4, ..f },
            Format { schedule: Schedule { suite: 3, ..schedule }, ..f },
        ] {
            assert!(read_header(&[bad], &raw).is_none());
        }
        for n in 0..raw.len() {
            assert!(read_header(&[f], &raw[..n]).is_none());
        }
        // Exercise the same shape decoder without installing a signing profile.
        raw.extend([0; 64 + 8 + 8 + 20 + 16]);
        raw.push(1);
        raw.extend([0; 20 + 32]);
        raw.extend(600_000u64.to_be_bytes());
        raw.extend([0; 32]);
        raw.extend(3u32.to_be_bytes());
        raw.extend([1, 2, 3]);
        let start = raw.len();
        let budget = Budget::new([1, 7219, 4], [1, 7219, 4]).unwrap();
        raw.extend_from_slice(budget.as_bytes());
        raw.extend([0; 897 + 666]);
        let parse = |bytes: &[u8]| super::super::shape_for(bytes, read_header(&[f], bytes));
        assert_eq!(parse(&raw), Some((super::super::SpendWitness::MeteredFalcon { genesis, chain: 7, from_daa: 6, budget }, 600_000)));
        assert!(super::super::spend_shape(&raw).is_none());
        let mut duplicate = raw.clone();
        duplicate.splice(start..start, budget.as_bytes().iter().copied());
        assert!(parse(&duplicate).is_none());
        raw.drain(start..start + 48);
        assert!(parse(&raw).is_none());
    }

    #[test]
    fn signed_triples_include_static_work_and_suballocate_f003() {
        let max = [31, 131072 - 1563, 127];
        let sub = [8, 65536, 32];
        let b = Budget::new(max, sub).unwrap();
        assert_eq!(&b.as_bytes()[8..16], &max[1].to_le_bytes());
        assert_eq!(&b.as_bytes()[24..32], &8u64.to_le_bytes());
        for axis in 0..3 {
            let mut d = max;
            d[axis] += 1;
            assert!(Budget::new(d, sub).is_none());
            d[axis] = u64::MAX;
            assert!(Budget::new(d, sub).is_none());
            let mut f = sub;
            f[axis] += 1;
            assert!(Budget::new(sub, f).is_none());
        }
        assert!(Budget::new(max, [9, 0, 0]).is_none());
        assert_eq!(Budget::new([0; 3], [0; 3]).unwrap().as_bytes(), &[0; 48]);
    }
}
