//! Purpose-independent publication for native repeated-cycle EXEC and PANEL.
//! New tags and domains preserve the original codecs. The native owner proves
//! prior Ready, the frozen consumer set, real holds and accepted timing.
use super::{
    Tb1DealerPoint, Tb1Field,
    fast_cycle_vss::{QualifiedRoundV1, coordinates},
    releases::{Tb1HolderRelease, Tb1ReleaseContext},
    signatures,
};
use crate::Hash64;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use sha3::{Digest, Sha3_512};
use std::{collections::BTreeMap, io};

pub const SHORT_TAG: &[u8; 8] = b"TB1CSF01";
pub const RELEASE_TAG: &[u8; 8] = b"TB1CLR01";
pub const CERTIFICATE_TAG: &[u8; 8] = b"TB1CCF01";
pub const SHORT_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/short-freeze/v1";
pub const RELEASE_DOMAIN: &[u8] = b"MISAKA/PALW/FastFinal600/ShareRelease/v1";
pub const SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
pub const SHORT_MESSAGE_BYTES: usize = 8 + 3 * 64;
pub const SHORT_PACKET_BYTES: usize = SHORT_MESSAGE_BYTES + 3 * (1 + SIGNATURE_BYTES);
pub const RELEASE_FIXED_BYTES: usize = 8 + 4 + 3 * 64 + 4 + 4;
pub const MAX_RELEASE_PACKET_BYTES: usize = RELEASE_FIXED_BYTES + 4 * 70 + SIGNATURE_BYTES;
pub const CERTIFICATE_BYTES: usize = 8 + 4 * 64 + 32;
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}

pub fn short_message(round: Hash64, close: Hash64, freeze: Hash64) -> Vec<u8> {
    [SHORT_TAG.as_slice(), round.as_byte_slice(), close.as_byte_slice(), freeze.as_byte_slice()].concat()
}
pub fn short_header(payload: &[u8]) -> io::Result<(Hash64, Hash64, Hash64)> {
    if payload.len() != SHORT_PACKET_BYTES || !payload.starts_with(SHORT_TAG) {
        return Err(invalid("invalid cycle short-freeze frame"));
    }
    Ok((
        Hash64::from_bytes(payload[8..72].try_into().expect("fixed freeze")),
        Hash64::from_bytes(payload[72..136].try_into().expect("fixed freeze")),
        Hash64::from_bytes(payload[136..200].try_into().expect("fixed freeze")),
    ))
}
pub fn verify_short(keys: &[[u8; 2592]; 4], payload: &[u8]) -> io::Result<u8> {
    short_header(payload)?;
    let mut previous = None;
    let mut mask = 0u8;
    for vote in payload[SHORT_MESSAGE_BYTES..].chunks_exact(1 + SIGNATURE_BYTES) {
        let seat = vote[0];
        if seat >= 4
            || previous.is_some_and(|p| p >= seat)
            || !signatures::verify(
                &MLDSA87VerificationKey::new(keys[seat as usize]),
                &vote[1..],
                &payload[..SHORT_MESSAGE_BYTES],
                SHORT_DOMAIN,
            )
        {
            return Err(invalid("cycle short-freeze lacks three distinct authenticated seats"));
        }
        previous = Some(seat);
        mask |= 1 << seat;
    }
    Ok(mask)
}

#[derive(Clone, Debug)]
pub struct CycleReleaseV1 {
    pub round: Hash64,
    pub qualification: Hash64,
    pub freeze: Hash64,
    pub holder: u8,
    pub shares: Vec<(usize, Tb1Field)>,
}
pub fn release_message(qualified: &QualifiedRoundV1, freeze: Hash64, holder: u8, shares: &[(usize, Tb1Field)]) -> io::Result<Vec<u8>> {
    qualified.validate()?;
    if holder >= 4
        || freeze == Hash64::default()
        || shares.len() != qualified.dealer_mask.count_ones() as usize
        || !shares.iter().map(|(i, _)| *i).eq((0..4).filter(|i| qualified.dealer_mask & (1 << i) != 0))
    {
        return Err(invalid("cycle release differs from full native qualified dealer set"));
    }
    let round = qualified.round.as_bytes();
    let row = Tb1HolderRelease {
        context: Tb1ReleaseContext { round_ref: &round, qual_root: qualified.qual_root.as_bytes(), freeze_id: freeze.as_bytes() },
        holder_slot: holder as usize,
        shares,
    };
    let message =
        signatures::release_message(&row, MAX_RELEASE_PACKET_BYTES).ok_or_else(|| invalid("cycle release preimage invalid"))?;
    Ok([RELEASE_TAG.as_slice(), &message].concat())
}
pub fn decode_release(payload: &[u8]) -> io::Result<CycleReleaseV1> {
    let n = payload.len().checked_sub(SIGNATURE_BYTES).ok_or_else(|| invalid("short cycle release"))?;
    if !(RELEASE_FIXED_BYTES..=MAX_RELEASE_PACKET_BYTES - SIGNATURE_BYTES).contains(&n)
        || !payload.starts_with(RELEASE_TAG)
        || payload[8..12] != 64u32.to_be_bytes()
    {
        return Err(invalid("invalid bounded cycle release frame"));
    }
    let holder = u32::from_be_bytes(payload[204..208].try_into().expect("fixed release"));
    let count = u32::from_be_bytes(payload[208..212].try_into().expect("fixed release")) as usize;
    if holder >= 4 || !(3..=4).contains(&count) || n != RELEASE_FIXED_BYTES + count * 70 {
        return Err(invalid("cycle release has wrong holder or qualified arity"));
    }
    let mut shares = Vec::with_capacity(count);
    let mut previous = None;
    for value in payload[RELEASE_FIXED_BYTES..n].chunks_exact(70) {
        let dealer = u32::from_be_bytes(value[..4].try_into().expect("fixed share")) as usize;
        if dealer >= 4 || previous.is_some_and(|p| p >= dealer) {
            return Err(invalid("cycle release columns not canonical"));
        }
        let field = Tb1Field::from_bytes(value[4..].try_into().expect("fixed share"))
            .ok_or_else(|| invalid("cycle release field outside modulus"))?;
        shares.push((dealer, field));
        previous = Some(dealer);
    }
    Ok(CycleReleaseV1 {
        round: Hash64::from_bytes(payload[12..76].try_into().expect("fixed release")),
        qualification: Hash64::from_bytes(payload[76..140].try_into().expect("fixed release")),
        freeze: Hash64::from_bytes(payload[140..204].try_into().expect("fixed release")),
        holder: holder as u8,
        shares,
    })
}
pub fn verify_release(
    keys: &[[u8; 2592]; 4],
    qualified: &QualifiedRoundV1,
    freeze: Hash64,
    payload: &[u8],
) -> io::Result<CycleReleaseV1> {
    let row = decode_release(payload)?;
    let expected = release_message(qualified, freeze, row.holder, &row.shares)?;
    let n = payload.len() - SIGNATURE_BYTES;
    if row.round != qualified.round
        || row.qualification != qualified.qual_root
        || row.freeze != freeze
        || payload[..n] != expected
        || !signatures::verify(&MLDSA87VerificationKey::new(keys[row.holder as usize]), &payload[n..], &expected, RELEASE_DOMAIN)
    {
        return Err(invalid("cycle release signature or frozen qualification differs"));
    }
    Ok(row)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct ReconstructedCycleSeedV1 {
    pub release_root: Hash64,
    pub seed: [u8; 32],
}

/// Reconstruct every qualified polynomial from three or four authenticated
/// native holders. With four rows the existing Berlekamp-Welch verifier can
/// correct one bad share; three rows must all support the same degree-one
/// polynomial. No certificate supplies its own y-values or claimed seed.
pub fn reconstruct(qualified: &QualifiedRoundV1, freeze: Hash64, packets: &[&[u8]]) -> io::Result<ReconstructedCycleSeedV1> {
    qualified.validate()?;
    if !(3..=4).contains(&packets.len()) {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "cycle release quorum pending"));
    }
    let mut releases = BTreeMap::new();
    for payload in packets {
        let row = decode_release(payload)?;
        let expected = release_message(qualified, freeze, row.holder, &row.shares)?;
        if row.round != qualified.round
            || row.qualification != qualified.qual_root
            || row.freeze != freeze
            || payload[..payload.len() - SIGNATURE_BYTES] != expected
            || releases.insert(row.holder, row).is_some()
        {
            return Err(invalid("reconstruction mixes cycle releases or repeats a holder"));
        }
    }
    let roster = coordinates();
    let mut constants = Vec::new();
    for dealer in (0..4).filter(|i| qualified.dealer_mask & (1 << i) != 0) {
        let points: Vec<_> = releases
            .values()
            .map(|r| Tb1DealerPoint {
                holder_slot: r.holder as usize,
                value: r.shares.iter().find(|(i, _)| *i == dealer).expect("full qualified columns").1,
            })
            .collect();
        let result = super::reconstruction::reconstruct_dealer(&roster, 1, &points, 20)
            .map_err(|_| invalid("cycle released shares do not reconstruct a qualified dealer"))?;
        constants.push((dealer, result.coefficients[0]));
    }
    let mut root = Sha3_512::new()
        .chain_update(b"MISAKA/PALW/FastFinal600/accepted-release-set/v1")
        .chain_update(qualified.round.as_byte_slice())
        .chain_update(qualified.qual_root.as_byte_slice())
        .chain_update(freeze.as_byte_slice());
    for (holder, row) in releases {
        Digest::update(&mut root, [holder]);
        for (dealer, value) in row.shares {
            Digest::update(&mut root, [dealer as u8]);
            Digest::update(&mut root, value.to_bytes());
        }
    }
    use sha3::{
        Shake256,
        digest::{ExtendableOutput, Update},
    };
    let mut seed_hash = Shake256::default();
    for bytes in [
        b"PALW-TB1/FastFinal600/beacon/v1".as_slice(),
        qualified.round.as_byte_slice(),
        qualified.qual_root.as_byte_slice(),
        freeze.as_byte_slice(),
    ] {
        Update::update(&mut seed_hash, &(bytes.len() as u32).to_be_bytes());
        Update::update(&mut seed_hash, bytes);
    }
    Update::update(&mut seed_hash, &(constants.len() as u32).to_be_bytes());
    for (dealer, value) in constants {
        Update::update(&mut seed_hash, &(dealer as u32).to_be_bytes());
        Update::update(&mut seed_hash, &value.to_bytes());
    }
    let mut seed = [0; 32];
    seed_hash.finalize_xof_into(&mut seed);
    Ok(ReconstructedCycleSeedV1 { release_root: Hash64::from_bytes(root.finalize().into()), seed })
}
/// Local custody slot for the exact accepted holder set. These names are
/// never serialized into the certificate or used as consensus evidence.
pub fn certificate_slot_name(releases: &[&[u8]]) -> io::Result<&'static str> {
    let mut mask = 0u8;
    for packet in releases {
        let bit = 1u8 << decode_release(packet)?.holder;
        if mask & bit != 0 { return Err(invalid("duplicate certificate holder")); }
        mask |= bit;
    }
    match mask {
        7 => Ok("certificate-012"),
        11 => Ok("certificate-013"),
        13 => Ok("certificate-023"),
        14 => Ok("certificate-123"),
        15 => Ok("certificate-4"),
        _ => Err(invalid("certificate slot lacks three distinct releases")),
    }
}

/// Recognize an obsolete local proposal after the last native share arrived.
/// This never admits a three-share certificate against a four-share parent.
/// Compare every binding including the recovered seed, and require the exact
/// earlier root to come from a subset of the current accepted releases.
pub fn superseded_certificate(
    qualified: &QualifiedRoundV1, close: Hash64, freeze: Hash64, releases: &[&[u8]], prior: &[u8],
) -> io::Result<bool> {
    if releases.len() != 4 { return Ok(false); }
    let (round, old_close, old_freeze, old) = certificate_header(prior)?;
    if (round, old_close, old_freeze) != (qualified.round, close, freeze) { return Ok(false); }
    let current = reconstruct(qualified, freeze, releases)?;
    if current.seed != old.seed || current.release_root == old.release_root { return Ok(false); }
    for omitted in 0..4 {
        let subset: Vec<_> = releases.iter().enumerate().filter_map(|(i, p)| (i != omitted).then_some(*p)).collect();
        if reconstruct(qualified, freeze, &subset).is_ok_and(|r| r == old) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn certificate_payload(round: Hash64, close: Hash64, freeze: Hash64, result: ReconstructedCycleSeedV1) -> Vec<u8> {
    [
        CERTIFICATE_TAG.as_slice(),
        round.as_byte_slice(),
        close.as_byte_slice(),
        freeze.as_byte_slice(),
        result.release_root.as_byte_slice(),
        &result.seed,
    ]
    .concat()
}
pub fn certificate_header(payload: &[u8]) -> io::Result<(Hash64, Hash64, Hash64, ReconstructedCycleSeedV1)> {
    if payload.len() != CERTIFICATE_BYTES || !payload.starts_with(CERTIFICATE_TAG) {
        return Err(invalid("invalid cycle certificate"));
    }
    Ok((
        Hash64::from_bytes(payload[8..72].try_into().expect("fixed certificate")),
        Hash64::from_bytes(payload[72..136].try_into().expect("fixed certificate")),
        Hash64::from_bytes(payload[136..200].try_into().expect("fixed certificate")),
        ReconstructedCycleSeedV1 {
            release_root: Hash64::from_bytes(payload[200..264].try_into().expect("fixed certificate")),
            seed: payload[264..296].try_into().expect("fixed certificate"),
        },
    ))
}
crate::palw_native_resource_v1::native_struct!(ReconstructedCycleSeedV1;release_root,seed);
crate::palw_native_resource_v1::wire::wire_struct!(ReconstructedCycleSeedV1;Hash64,[u8;32]);

#[cfg(test)]
mod tests {
    use super::*;
    use libcrux_ml_dsa::ml_dsa_87;
    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn field(n: u64) -> Tb1Field {
        let mut bytes = [0; 66];
        bytes[58..].copy_from_slice(&n.to_be_bytes());
        Tb1Field::from_bytes(&bytes).unwrap()
    }
    fn qualified() -> QualifiedRoundV1 {
        QualifiedRoundV1 { round: h(1), ready_cut: h(2), ready_blue: 9, qual_root: h(3), roster_root: h(4), dealer_mask: 15 }
    }
    #[test]
    fn independent_cycle_release_authenticates_context_and_corrects_one_bad_holder() {
        let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 151; 32]));
        let keys: [[u8; 2592]; 4] = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
        let q = qualified();
        let freeze = h(10);
        let packet = |holder: usize, bad: bool, domain: &[u8]| {
            let shares: Vec<_> =
                (0..4).map(|d| (d, field(101 + d as u64 + (d as u64 + 2) * (holder as u64 + 1) + if bad { 17 } else { 0 }))).collect();
            let mut message = release_message(&q, freeze, holder as u8, &shares).unwrap();
            let signature = ml_dsa_87::sign(&actors[holder].signing_key, &message, domain, [0; 32]).unwrap();
            message.extend_from_slice(signature.as_slice());
            message
        };
        let honest: Vec<_> = (0..4).map(|h| packet(h, false, RELEASE_DOMAIN)).collect();
        for bytes in &honest {
            verify_release(&keys, &q, freeze, bytes).unwrap();
        }
        let three: Vec<_> = honest[..3].iter().map(Vec::as_slice).collect();
        let expected = reconstruct(&q, freeze, &three).unwrap();
        let four: Vec<_> = honest.iter().map(Vec::as_slice).collect();
        assert_eq!(reconstruct(&q, freeze, &four).unwrap().seed, expected.seed);
        let bad = packet(3, true, RELEASE_DOMAIN);
        let corrected = reconstruct(&q, freeze, &[&honest[0], &honest[1], &honest[2], &bad]).unwrap();
        assert_eq!(corrected.seed, expected.seed);
        assert_ne!(corrected.release_root, expected.release_root);
        assert!(reconstruct(&q, freeze, &[&honest[0], &honest[1], &bad]).is_err());
        assert!(reconstruct(&q, freeze, &[&honest[0], &honest[0], &honest[2]]).is_err());
        assert!(reconstruct(&q, h(99), &three).is_err());
        assert!(verify_release(&keys, &q, freeze, &packet(0, false, b"old-domain")).is_err());
        let mut altered = q;
        altered.qual_root = h(66);
        assert!(verify_release(&keys, &altered, freeze, &honest[0]).is_err());
        let payload = certificate_payload(q.round, h(11), freeze, expected);
        assert_eq!(certificate_header(&payload).unwrap(), (q.round, h(11), freeze, expected));
        let mut trailing = payload;
        trailing.push(0);
        assert!(certificate_header(&trailing).is_err());
    }
    #[test]
    fn cycle_short_freeze_requires_exact_three_sorted_new_domain_signatures() {
        let actors: [_; 4] = std::array::from_fn(|i| ml_dsa_87::generate_key_pair([i as u8 + 171; 32]));
        let keys: [[u8; 2592]; 4] = std::array::from_fn(|i| actors[i].verification_key.as_slice().try_into().unwrap());
        let packet = |seats: &[u8], domain: &[u8]| {
            let message = short_message(h(1), h(2), h(3));
            let mut bytes = message.clone();
            for &seat in seats {
                let sig = ml_dsa_87::sign(&actors[seat as usize].signing_key, &message, domain, [0; 32]).unwrap();
                bytes.push(seat);
                bytes.extend_from_slice(sig.as_slice());
            }
            bytes
        };
        assert_eq!(verify_short(&keys, &packet(&[0, 1, 3], SHORT_DOMAIN)).unwrap(), 11);
        assert!(verify_short(&keys, &packet(&[0, 0, 3], SHORT_DOMAIN)).is_err());
        assert!(verify_short(&keys, &packet(&[0, 3, 1], SHORT_DOMAIN)).is_err());
        assert!(verify_short(&keys, &packet(&[0, 1], SHORT_DOMAIN)).is_err());
        assert!(verify_short(&keys, &packet(&[0, 1, 2, 3], SHORT_DOMAIN)).is_err());
        assert!(verify_short(&keys, &packet(&[0, 1, 3], b"old-short-freeze")).is_err());
        let mut changed = packet(&[0, 1, 3], SHORT_DOMAIN);
        changed[20] ^= 1;
        assert!(verify_short(&keys, &changed).is_err());
    }
}
